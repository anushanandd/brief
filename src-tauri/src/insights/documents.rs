//! What the user's documents mean beside their accounts: each pay statement's deposit found in
//! a bank account; a W-2 predicted from the year's last pay statement and checked when it
//! comes; how long each document is worth keeping; and the year's income as the documents
//! state it.
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Duration, NaiveDate};
use serde::Serialize;
use ts_rs::TS;

use super::calendar;
use crate::documents::{Document, Kind};
use crate::finance_contract::{Account, Transaction};
use crate::numeric::{from_minor, minor_units, round2};
use crate::transaction_policy::Kind as TransactionKind;

#[derive(Clone, Debug, Default, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct Documents {
    /// This tax year and last, newest first.
    pub years: Vec<TaxYear>,
    /// Each pay statement's deposits and the transactions they arrived as.
    pub pay: Vec<PayLink>,
    /// How long each document is worth keeping.
    pub keep: Vec<Keep>,
    /// Documents with a figure still to confirm.
    pub to_review: usize,
    /// Documents a newer reader would read better.
    pub outdated: Vec<String>,
    /// Transactions a document confirms: a pay statement's deposit, or a statement row.
    pub evidence: Vec<Evidence>,
    /// Tax forms another counts in their place: an original a corrected form replaced, or a
    /// second copy of one form.
    pub superseded: Vec<String>,
}

/// A transaction a document states: the same amount, in the account the document names,
/// within days of the date it gives.
#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "DocumentEvidence")]
pub struct Evidence {
    pub transaction_id: String,
    pub document_id: String,
    /// `pay` for a pay statement's deposit, `statement` for a statement's row.
    pub kind: &'static str,
}

#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "DocumentTaxYear")]
pub struct TaxYear {
    pub year: i32,
    pub predictions: Vec<W2Prediction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub income: Option<Income>,
}

#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct W2Prediction {
    pub employer: String,
    /// The pay statement the prediction comes from: the year's latest.
    pub from_document: String,
    pub from_date: NaiveDate,
    pub boxes: Vec<PredictedBox>,
    /// The W-2 it was checked against, once the user has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub w2: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct PredictedBox {
    pub key: String,
    pub label: String,
    pub predicted: f64,
    /// What the W-2 says, when it is in and states this box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actual: Option<f64>,
    /// The W-2 states it more than a dollar away from the prediction.
    pub differs: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct PayLink {
    pub document_id: String,
    pub date: NaiveDate,
    pub amount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mask: Option<String>,
    /// The transaction the deposit arrived as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub transaction_id: Option<String>,
    /// The account the statement names, when Brief tracks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct Keep {
    pub document_id: String,
    /// Safe to discard after this day; absent while it stays needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub until: Option<NaiveDate>,
    pub reason: String,
}

/// The year's income as its documents state it, and what it suggests for the tax profile.
#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct Income {
    /// W-2 box 1, or the pay statements' prediction of it.
    pub wages: f64,
    /// W-2 box 5 the same way.
    pub medicare_wages: f64,
    /// `w2` once every employer's W-2 is in; `payStatements` otherwise.
    pub wages_from: &'static str,
    /// Employers seen only in payroll deposits, with no pay statement or W-2, whose wages
    /// `wages` leaves out.
    pub uncounted_employers: Vec<String>,
    /// Contractor pay: 1099-NEC box 1, else what arrived from contractors' payers.
    pub self_employment: f64,
    /// For last year, the contractor deposits this year may still bring (`tax::still_to_come`).
    pub self_employment_later: f64,
    /// Absent in a year whose Social Security wage base isn't in the tables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub self_employment_tax: Option<f64>,
    /// Wages and self-employment less half that tax and the standard deduction; absent
    /// without a filing status or the year's tables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub taxable_income: Option<f64>,
}

/// Whether two names are the same payer: a shared word of four letters or more.
pub(super) fn same_payer(left: &str, right: &str) -> bool {
    let words = |text: &str| {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.len() >= 4)
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
    };
    const COMMON: [&str; 9] = [
        "payroll", "deposit", "direct", "services", "service", "group", "company", "corp", "funds",
    ];
    let left = words(left);
    words(right)
        .iter()
        .any(|word| !COMMON.contains(&word.as_str()) && left.contains(word))
}

/// A payer's name from a deposit's descriptor, without the words banks add.
fn payer(transaction: &Transaction) -> Option<String> {
    let text = transaction.merchant.to_lowercase();
    const NOT_PAYERS: [&str; 12] = [
        "transfer", "trnsfr", "zelle", "venmo", "refund", "irs", "treas", "tax", "interest",
        "dividend", "chase", "cash app",
    ];
    if NOT_PAYERS.iter().any(|word| text.contains(word)) {
        return None;
    }
    let name = transaction
        .merchant
        .split_whitespace()
        .filter(|word| {
            let lower = word.to_lowercase();
            ![
                "payroll", "direct", "dep", "deposit", "funds", "recvd", "ppd", "id:",
            ]
            .contains(&lower.as_str())
                && word.chars().any(char::is_alphabetic)
        })
        .collect::<Vec<_>>()
        .join(" ");
    (name.chars().filter(|c| c.is_alphabetic()).count() >= 4).then_some(name)
}

fn payroll(transaction: &Transaction) -> bool {
    let text = transaction.descriptors().to_lowercase();
    text.contains("payroll") || text.contains("salary")
}

fn day(text: Option<&str>) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text?, "%Y-%m-%d").ok()
}

fn is_form(document: &Document, family: &str) -> bool {
    document
        .form
        .as_deref()
        .is_some_and(|form| form.starts_with(family))
}

/// One tax form as it counts: its figures, with any correction's laid over them.
struct Form {
    document: Document,
    /// The documents it counts in place of.
    replaces: Vec<String>,
}

/// The year's tax forms of one family (`W-2`, `1099-NEC`) as they count. Forms from one payer
/// with the same box 1 and box 2 are copies of one form; a corrected form replaces the boxes
/// it states and keeps the rest; two different forms from one payer both count.
fn forms(documents: &[Document], year: i32, family: &str) -> Vec<Form> {
    let mut payers = Vec::<(String, Vec<&Document>)>::new();
    for document in documents.iter().filter(|document| {
        document.kind == Kind::TaxForm
            && document.tax_year == Some(year)
            && is_form(document, family)
    }) {
        let issuer = document.issuer.clone().unwrap_or_default();
        match payers
            .iter_mut()
            .find(|(known, _)| same_payer(known, &issuer))
        {
            Some((_, group)) => group.push(document),
            None => payers.push((issuer, vec![document])),
        }
    }
    let cents = |document: &Document, key: &str| document.amount(key).map(minor_units);
    let mut forms = Vec::new();
    for (_, group) in payers {
        let (corrections, originals): (Vec<_>, Vec<_>) =
            group.into_iter().partition(|document| document.corrected);
        let mut counted = Vec::<Form>::new();
        for original in originals {
            match counted.iter_mut().find(|form| {
                ["box1", "box2"]
                    .iter()
                    .all(|key| cents(&form.document, key) == cents(original, key))
            }) {
                Some(form) => form.replaces.push(original.id.clone()),
                None => counted.push(Form {
                    document: original.clone(),
                    replaces: Vec::new(),
                }),
            }
        }
        for correction in corrections {
            // shortcut: a correction from a payer with several different forms applies to the
            // first, until the reader reads the control number that says which.
            let Some(form) = counted.first_mut() else {
                counted.push(Form {
                    document: correction.clone(),
                    replaces: Vec::new(),
                });
                continue;
            };
            for field in correction
                .fields
                .iter()
                .filter(|field| field.amount.is_some() || field.text.is_some())
            {
                match form
                    .document
                    .fields
                    .iter_mut()
                    .find(|saved| saved.key == field.key)
                {
                    Some(saved) => *saved = field.clone(),
                    None => form.document.fields.push(field.clone()),
                }
            }
            form.replaces.push(std::mem::replace(
                &mut form.document.id,
                correction.id.clone(),
            ));
        }
        forms.extend(counted);
    }
    forms
}

pub struct Inputs<'a> {
    pub documents: &'a [Document],
    pub transactions: &'a [Transaction],
    pub accounts: &'a [Account],
    pub filing_status: Option<&'a str>,
}

pub fn documents(inputs: Inputs<'_>, today: NaiveDate) -> Documents {
    let Inputs {
        documents,
        transactions,
        accounts,
        filing_status,
    } = inputs;
    let pay = pay_links(documents, transactions, accounts);
    let years = [today.year(), today.year() - 1]
        .into_iter()
        .map(|year| tax_year(year, documents, transactions, filing_status, today))
        .collect();
    let mut evidence = pay
        .iter()
        .filter_map(|link| {
            Some(Evidence {
                transaction_id: link.transaction_id.clone()?,
                document_id: link.document_id.clone(),
                kind: "pay",
            })
        })
        .collect::<Vec<_>>();
    evidence.extend(statement_evidence(documents, transactions));
    Documents {
        years,
        pay,
        evidence,
        superseded: [today.year(), today.year() - 1]
            .into_iter()
            .flat_map(|year| ["W-2", "1099-NEC"].map(|family| forms(documents, year, family)))
            .flatten()
            .flat_map(|form| form.replaces)
            .collect(),
        keep: documents.iter().map(keep).collect(),
        to_review: documents
            .iter()
            .filter(|document| !document.reviewed && !document.fields.is_empty())
            .count(),
        // What an older reader read. A statement already in history takes a new reading's
        // rows only when their days and amounts are unchanged.
        outdated: documents
            .iter()
            .filter(|document| {
                document.reader < crate::documents::READER_VERSION
                    && matches!(
                        document.kind,
                        Kind::Payslip | Kind::TaxForm | Kind::Statement
                    )
            })
            .map(|document| document.id.clone())
            .collect(),
    }
}

/// Each statement's rows matched to the account's transactions: the same signed amount, posted
/// within three days of the row. A row and a transaction each match once, the nearest first.
fn statement_evidence(documents: &[Document], transactions: &[Transaction]) -> Vec<Evidence> {
    let mut evidence = Vec::new();
    let mut used = BTreeSet::new();
    for document in documents
        .iter()
        .filter(|document| document.kind == Kind::Statement)
    {
        let (Some(account_id), Some(csv)) = (&document.account_id, &document.statement_csv) else {
            continue;
        };
        let Ok(parsed) = crate::statements::parse(csv.as_bytes()) else {
            continue;
        };
        let mut candidates = Vec::new();
        for (row, statement_row) in parsed.rows.iter().enumerate() {
            let amount = minor_units(statement_row.amount.try_into().unwrap_or(0.0));
            for transaction in transactions.iter().filter(|transaction| {
                !transaction.pending
                    && transaction.account_id.as_deref() == Some(account_id.as_str())
                    && minor_units(transaction.amount) == amount
            }) {
                let Some(posted) = calendar::transaction_date(
                    transaction
                        .posted_on
                        .as_deref()
                        .unwrap_or(&transaction.date),
                ) else {
                    continue;
                };
                let offset = (posted - statement_row.posted_on).num_days().abs();
                if offset <= 3 {
                    candidates.push((offset, row, transaction.id.as_str()));
                }
            }
        }
        candidates.sort();
        let mut rows = BTreeSet::new();
        for (_, row, id) in candidates {
            if !rows.contains(&row) && !used.contains(id) {
                rows.insert(row);
                used.insert(id.to_owned());
                evidence.push(Evidence {
                    transaction_id: id.to_owned(),
                    document_id: document.id.clone(),
                    kind: "statement",
                });
            }
        }
    }
    evidence
}

/// Each pay statement's deposits matched to transactions: the same amount within three days
/// before the check date to five after, in the account the statement names when Brief tracks
/// it. A transaction answers one deposit only.
fn pay_links(
    documents: &[Document],
    transactions: &[Transaction],
    accounts: &[Account],
) -> Vec<PayLink> {
    let mut used = BTreeSet::new();
    let mut links = Vec::new();
    let mut payslips = documents
        .iter()
        .filter(|document| document.kind == Kind::Payslip)
        .filter_map(|document| Some((day(document.date.as_deref())?, document)))
        .collect::<Vec<_>>();
    payslips.sort_by_key(|(date, document)| (*date, document.id.clone()));
    for (date, document) in payslips {
        for deposit in &document.deposits {
            let account = deposit.mask.as_deref().and_then(|mask| {
                accounts.iter().find(|account| {
                    account
                        .mask
                        .as_deref()
                        .is_some_and(|known| known.ends_with(mask) || mask.ends_with(known))
                })
            });
            let found = transactions
                .iter()
                .filter(|transaction| !transaction.pending && !used.contains(&transaction.id))
                .filter(|transaction| {
                    minor_units(transaction.amount) == minor_units(deposit.amount)
                })
                .filter(|transaction| {
                    account.is_none_or(|account| {
                        transaction.account_id.as_deref() == Some(account.id.as_str())
                    })
                })
                .filter_map(|transaction| {
                    let arrived = calendar::transaction_date(&transaction.date)?;
                    let offset = (arrived - date).num_days();
                    (-3..=5)
                        .contains(&offset)
                        .then_some((offset.abs(), transaction))
                })
                .min_by_key(|(offset, transaction)| (*offset, transaction.id.clone()))
                .map(|(_, transaction)| transaction.id.clone());
            if let Some(id) = &found {
                used.insert(id.clone());
            }
            links.push(PayLink {
                document_id: document.id.clone(),
                date,
                amount: deposit.amount,
                mask: deposit.mask.clone(),
                transaction_id: found,
                account_id: account.map(|account| account.id.clone()),
            });
        }
    }
    links
}

/// One employer's pay carried to the year's end from its latest pay statement: what the year
/// has paid and withheld so far, and that plus a regular period's pay for each pay period
/// left. Wages are W-2 box 1 wages (gross less pre-tax benefits, HSA, and 401(k) deferrals).
#[derive(Clone, Debug, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
pub struct PayProjection {
    pub employer: String,
    pub document_id: String,
    /// The statement's check date.
    pub date: NaiveDate,
    /// Which pay period of the year the statement is, and how many the year has.
    pub period: u32,
    pub periods: u32,
    pub wages_to_date: f64,
    pub withheld_to_date: f64,
    pub projected_wages: f64,
    pub projected_withholding: f64,
    /// Box 5: box 1 wages with the 401(k) deferrals added back.
    pub projected_medicare_wages: f64,
}

/// Pay periods a year has, from a statement's period: weekly and every two weeks by its
/// length, twice a month when it runs the 1st to the 15th or the 16th to the month's end, and
/// monthly when it covers a whole month. Anything else is unknown.
fn periods_per_year(start: NaiveDate, end: NaiveDate) -> Option<u32> {
    let days = (end - start).num_days() + 1;
    let month_end = |date: NaiveDate| (date + Duration::days(1)).month() != date.month();
    let half_month = (start.day() == 1 && end.day() == 15)
        || (start.day() == 16 && month_end(end) && start.month() == end.month());
    match days {
        _ if half_month => Some(24),
        _ if start.day() == 1 && month_end(end) && start.month() == end.month() => Some(12),
        6..=8 => Some(52),
        13..=15 => Some(26),
        _ => None,
    }
}

/// Which of the year's `periods` pay periods a check dated `date` is: by its day of the year
/// for weekly and two-weekly pay, by its half-month or month otherwise.
fn period_of(date: NaiveDate, periods: u32) -> u32 {
    let index = match periods {
        52 => date.ordinal().div_ceil(7),
        26 => date.ordinal().div_ceil(14),
        24 => (date.month() - 1) * 2 + if date.day() <= 15 { 1 } else { 2 },
        _ => date.month(),
    };
    index.clamp(1, periods)
}

/// Each employer's pay carried to the end of `year`: the year so far from its latest pay
/// statement that year, and regular pay for each period left. Regular pay is the period of
/// the lower middle of the last three statements that print one, so a bonus or vest counts
/// once, in the year so far. An employer whose statements don't print a period, the
/// period's gross and federal withholding, and their year-to-date amounts, or whose latest
/// statement doesn't balance, can't be carried forward, so the whole projection is
/// unavailable (`None`) rather than short by that employer.
pub fn pay_projections(year: i32, documents: &[Document]) -> Option<Vec<PayProjection>> {
    let mut statements = BTreeMap::<String, Vec<&Document>>::new();
    for document in documents.iter().filter(|document| {
        document.kind == Kind::Payslip
            && document.tax_year == Some(year)
            && document.issuer.is_some()
    }) {
        let employer = document.issuer.clone().unwrap_or_default();
        let key = statements
            .keys()
            .find(|known| same_payer(known, &employer))
            .cloned()
            .unwrap_or(employer);
        statements.entry(key).or_default().push(document);
    }
    // Box 1 wages for the period or the year so far.
    let wages = |value: &dyn Fn(&str) -> Option<f64>| -> Option<f64> {
        let part = |key: &str| value(key).unwrap_or_default();
        Some(value("gross")? - part("hsa") - part("pretaxBenefits") - part("pretax401k"))
    };
    statements
        .into_iter()
        .map(|(employer, mut statements)| {
            // Two statements on one day are in the order their year-to-date gross grew.
            statements.sort_by(|left, right| {
                let key =
                    |document: &Document| (day(document.date.as_deref()), document.ytd("gross"));
                key(left)
                    .partial_cmp(&key(right))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            // A reading that doesn't balance to net pay misread a figure, unless the user has
            // since looked over every one.
            let balanced = |document: &Document| {
                document.reviewed || document.checks.iter().all(|check| check.passed)
            };
            let document = *statements.last()?;
            if !balanced(document) {
                return None;
            }
            let mut recent = statements
                .iter()
                .rev()
                .filter(|statement| balanced(statement))
                .filter_map(|statement| {
                    let periods = periods_per_year(
                        day(statement.period_start.as_deref())?,
                        day(statement.period_end.as_deref())?,
                    )?;
                    Some((
                        wages(&|key| statement.amount(key))?,
                        statement.amount("federalWithholding")?,
                        periods,
                        statement.amount("pretax401k").unwrap_or_default(),
                        statement.amount("gross").map(minor_units)
                            == statement.ytd("gross").map(minor_units),
                    ))
                })
                .take(3)
                .collect::<Vec<_>>();
            // The year's first check from an employer may pay part of a period, so it sets
            // regular pay only when no other statement can.
            if recent.iter().any(|statement| !statement.4) {
                recent.retain(|statement| !statement.4);
            }
            recent.sort_by(|left, right| left.0.total_cmp(&right.0));
            let (period_wages, period_withheld, periods, period_deferral, _) =
                *recent.get(recent.len().checked_sub(1)? / 2)?;
            let date = day(document.date.as_deref())?;
            let period = period_of(date, periods);
            let left = f64::from(periods - period);
            let wages_to_date = wages(&|key| document.ytd(key))?;
            let withheld_to_date = document.ytd("federalWithholding")?;
            // Medicare wages keep the 401(k) deferrals box 1 leaves out.
            let medicare_to_date = wages_to_date + document.ytd("pretax401k").unwrap_or_default();
            Some(PayProjection {
                employer,
                document_id: document.id.clone(),
                date,
                period,
                periods,
                wages_to_date: round2(wages_to_date),
                withheld_to_date: round2(withheld_to_date),
                projected_wages: round2(wages_to_date + left * period_wages),
                projected_withholding: round2(withheld_to_date + left * period_withheld),
                projected_medicare_wages: round2(
                    medicare_to_date + left * (period_wages + period_deferral),
                ),
            })
        })
        .collect()
}

/// The year's latest pay statement from each employer, and what it says the W-2 will show.
fn predictions(year: i32, documents: &[Document]) -> Vec<W2Prediction> {
    let mut latest = BTreeMap::<String, &Document>::new();
    for document in documents.iter().filter(|document| {
        document.kind == Kind::Payslip
            && document.tax_year == Some(year)
            && document.issuer.is_some()
    }) {
        let employer = document.issuer.clone().unwrap_or_default();
        let key = latest
            .keys()
            .find(|known| same_payer(known, &employer))
            .cloned()
            .unwrap_or(employer);
        match latest.get(&key) {
            Some(known) if known.date >= document.date => {}
            _ => {
                latest.insert(key, document);
            }
        }
    }
    let wage_base = super::tax::social_security_wage_base(year);
    let w2s = forms(documents, year, "W-2");
    latest
        .into_iter()
        .filter_map(|(employer, document)| {
            let ytd = |key: &str| document.ytd(key).unwrap_or_default();
            let gross = document.ytd("gross")?;
            // Section 125 benefits and HSA contributions leave every wage box; 401(k) deferrals
            // leave box 1 only.
            let pretax = ytd("hsa") + ytd("pretaxBenefits");
            let box1 = gross - pretax - ytd("pretax401k");
            let mut boxes = vec![
                ("box1", "Wages, tips, other compensation", box1),
                (
                    "box2",
                    "Federal income tax withheld",
                    ytd("federalWithholding"),
                ),
                (
                    "box4",
                    "Social Security tax withheld",
                    ytd("socialSecurityTax"),
                ),
                ("box5", "Medicare wages and tips", gross - pretax),
                ("box6", "Medicare tax withheld", ytd("medicareTax")),
                ("box16", "State wages", box1),
                ("box17", "State income tax", ytd("stateWithholding")),
            ];
            // Box 3 stops at the wage base, so it can't be predicted without one.
            if let Some(base) = wage_base {
                boxes.insert(
                    2,
                    ("box3", "Social Security wages", (gross - pretax).min(base)),
                );
            }
            for (key, label, value) in [
                (
                    "box12:D",
                    "Box 12, code D (401(k) pre-tax)",
                    ytd("pretax401k"),
                ),
                ("box12:AA", "Box 12, code AA (Roth 401(k))", ytd("roth401k")),
                ("box12:W", "Box 12, code W (HSA)", ytd("hsa")),
            ] {
                if value > 0.0 {
                    boxes.push((key, label, value));
                }
            }
            let w2 = w2s.iter().map(|form| &form.document).find(|candidate| {
                candidate
                    .issuer
                    .as_deref()
                    .is_some_and(|issuer| same_payer(issuer, &employer))
            });
            Some(W2Prediction {
                employer,
                from_document: document.id.clone(),
                from_date: day(document.date.as_deref())?,
                boxes: boxes
                    .into_iter()
                    .map(|(key, label, predicted)| {
                        let actual = w2.and_then(|w2| w2.amount(key));
                        PredictedBox {
                            key: key.into(),
                            label: label.into(),
                            predicted: round2(predicted),
                            differs: actual.is_some_and(|actual| {
                                (minor_units(actual) - minor_units(predicted)).abs() > 100
                            }),
                            actual,
                        }
                    })
                    .collect(),
                w2: w2.map(|w2| w2.id.clone()),
            })
        })
        .collect()
}

fn tax_year(
    year: i32,
    documents: &[Document],
    transactions: &[Transaction],
    filing_status: Option<&str>,
    today: NaiveDate,
) -> TaxYear {
    let posted = calendar::posted_through(transactions, today);
    let in_year = posted
        .iter()
        .filter(|(date, _)| date.year() == year)
        .collect::<Vec<_>>();
    // Each employer: one whose pay statements or W-2 Brief has, or whose payroll arrived.
    let mut employers = Vec::<(String, &'static str)>::new();
    for document in documents.iter().filter(|document| {
        document.tax_year == Some(year)
            && (document.kind == Kind::Payslip || is_form(document, "W-2"))
    }) {
        if let Some(issuer) = &document.issuer {
            if !employers.iter().any(|(known, _)| same_payer(known, issuer)) {
                employers.push((
                    issuer.clone(),
                    if document.kind == Kind::Payslip {
                        "Pay statements"
                    } else {
                        "Your W-2"
                    },
                ));
            }
        }
    }
    let known_employers = documents
        .iter()
        .filter(|document| document.kind == Kind::Payslip || is_form(document, "W-2"))
        .filter_map(|document| document.issuer.clone())
        .collect::<Vec<_>>();
    // Each contractor's pay in cents, and for last year the part still to come this year.
    let mut contractors = BTreeMap::<String, (i64, i64)>::new();
    for (date, transaction) in in_year.iter().filter(|(_, transaction)| {
        transaction.kind() == Some(TransactionKind::Income) && transaction.amount > 0.0
    }) {
        let Some(name) = payer(transaction) else {
            continue;
        };
        if payroll(transaction) {
            // Named as a known employer when one matches, so it isn't listed twice.
            let name = known_employers
                .iter()
                .find(|known| same_payer(known, &name))
                .cloned()
                .unwrap_or(name);
            if !employers.iter().any(|(known, _)| same_payer(known, &name)) {
                employers.push((name, "Payroll deposits"));
            }
        } else if !known_employers.iter().any(|known| same_payer(known, &name)) {
            let later = year == today.year() - 1
                && super::tax::still_to_come(
                    *date,
                    today,
                    posted
                        .iter()
                        .filter(|(other, deposit)| {
                            other.year() == today.year()
                                && deposit.amount > 0.0
                                && deposit.kind() == Some(TransactionKind::Income)
                                && payer(deposit).is_some_and(|other| same_payer(&other, &name))
                        })
                        .map(|(other, _)| *other),
                );
            let key = contractors
                .keys()
                .find(|known| same_payer(known, &name))
                .cloned()
                .unwrap_or(name);
            let paid = contractors.entry(key).or_default();
            paid.0 += minor_units(transaction.amount);
            if later {
                paid.1 += minor_units(transaction.amount);
            }
        }
    }
    let predictions = predictions(year, documents);
    let income = income(
        year,
        documents,
        &predictions,
        &employers,
        &contractors,
        filing_status,
    );
    TaxYear {
        year,
        predictions,
        income,
    }
}

/// Wages from W-2s, or predicted from pay statements while any is missing; contractor pay from
/// 1099-NECs, or what arrived from a payer with none; and self-employment tax on it.
fn income(
    year: i32,
    documents: &[Document],
    predictions: &[W2Prediction],
    employers: &[(String, &'static str)],
    contractors: &BTreeMap<String, (i64, i64)>,
    filing_status: Option<&str>,
) -> Option<Income> {
    let w2s = forms(documents, year, "W-2");
    let w2s = w2s.iter().map(|form| &form.document).collect::<Vec<_>>();
    let all_in = !employers.is_empty()
        && employers.iter().all(|(employer, _)| {
            w2s.iter().any(|w2| {
                w2.issuer
                    .as_deref()
                    .is_some_and(|issuer| same_payer(issuer, employer))
            })
        });
    let uncounted_employers = employers
        .iter()
        .filter(|(employer, _)| {
            !predictions
                .iter()
                .any(|prediction| same_payer(&prediction.employer, employer))
                && !w2s.iter().any(|w2| {
                    w2.issuer
                        .as_deref()
                        .is_some_and(|issuer| same_payer(issuer, employer))
                })
        })
        .map(|(employer, _)| employer.clone())
        .collect::<Vec<_>>();
    let (wages, social_wages, medicare_wages, wages_from) = if all_in {
        let sum = |key: &str| w2s.iter().filter_map(|w2| w2.amount(key)).sum::<f64>();
        (sum("box1"), sum("box3"), sum("box5"), "w2")
    } else {
        let predicted = |key: &str| {
            predictions
                .iter()
                .filter_map(|prediction| prediction.boxes.iter().find(|item| item.key == key))
                .map(|item| item.actual.unwrap_or(item.predicted))
                .sum::<f64>()
        };
        // An employer whose W-2 is in but who sent no pay statements counts from the W-2.
        let unpredicted = w2s
            .iter()
            .filter(|w2| {
                !predictions.iter().any(|prediction| {
                    w2.issuer
                        .as_deref()
                        .is_some_and(|issuer| same_payer(issuer, &prediction.employer))
                })
            })
            .collect::<Vec<_>>();
        let both = |key: &str| {
            predicted(key)
                + unpredicted
                    .iter()
                    .filter_map(|w2| w2.amount(key))
                    .sum::<f64>()
        };
        (both("box1"), both("box3"), both("box5"), "payStatements")
    };
    let nec = forms(documents, year, "1099-NEC");
    let nec = nec.iter().map(|form| &form.document).collect::<Vec<_>>();
    let arrived = contractors
        .iter()
        .filter(|(name, _)| {
            !nec.iter().any(|form| {
                form.issuer
                    .as_deref()
                    .is_some_and(|issuer| same_payer(issuer, name))
            })
        })
        .map(|(_, (cents, _))| from_minor(*cents))
        .filter(|paid| *paid >= 100.0)
        .sum::<f64>();
    // Deposits are dated where a 1099-NEC isn't, so every contractor's later pay counts.
    let self_employment_later = from_minor(
        contractors
            .values()
            .filter(|(cents, _)| *cents >= 10_000)
            .map(|(_, later)| later)
            .sum(),
    );
    let self_employment = nec
        .iter()
        .filter_map(|form| form.amount("box1"))
        .sum::<f64>()
        + arrived;
    if wages <= 0.0 && self_employment <= 0.0 && uncounted_employers.is_empty() {
        return None;
    }
    let self_employment_tax = super::tax::self_employment_tax(year, self_employment, social_wages);
    // Wages left out make the taxable income unknown, not low.
    let taxable_income = filing_status
        .filter(|_| uncounted_employers.is_empty())
        .and_then(|status| super::tax::standard_deduction(year, status))
        .zip(self_employment_tax)
        .map(|(deduction, self_employment_tax)| {
            round2((wages + self_employment - self_employment_tax / 2.0 - deduction).max(0.0))
        });
    Some(Income {
        wages: round2(wages),
        medicare_wages: round2(medicare_wages),
        wages_from,
        uncounted_employers,
        self_employment: round2(self_employment),
        self_employment_later,
        self_employment_tax,
        taxable_income,
    })
}

/// How long a document is worth keeping. Tax forms and statements: three years after the
/// return for their year is due. Pay statements: until the year's W-2 agrees with them. Forms
/// that prove what was paid for shares or put into a Roth: while the account or shares are held.
fn keep(document: &Document) -> Keep {
    let filed = |year: i32| NaiveDate::from_ymd_opt(year + 4, 4, 15);
    let (until, reason) = match (document.kind, document.form.as_deref()) {
        (Kind::TaxForm, Some("5498")) => (
            None,
            "Proves Roth contributions; keep while the IRA is open",
        ),
        (Kind::TaxForm, Some("3922")) => (
            None,
            "Proves what the shares cost; keep until three years after selling them",
        ),
        (Kind::Payslip, _) => (None, "Keep until the year's W-2 matches it"),
        (Kind::TaxForm | Kind::TaxReturn | Kind::Statement | Kind::Export, _) => (
            document.tax_year.and_then(filed),
            "Three years after that year's return is due",
        ),
        (Kind::Other, _) => (None, "Keep as long as it's useful"),
    };
    Keep {
        document_id: document.id.clone(),
        until,
        reason: reason.into(),
    }
}

/// What calls for the user: pay that didn't arrive where its statement says, and a W-2 that
/// disagrees with the year's pay statements.
pub fn needs(
    documents: &Documents,
    all: &[Document],
    today: NaiveDate,
) -> Vec<super::attention::AttentionItem> {
    use super::attention::{AttentionItem, Item, Severity};
    let mut needs = Vec::new();
    for link in documents.pay.iter().filter(|link| {
        link.transaction_id.is_none()
            && link.account_id.is_some()
            && today > link.date + Duration::days(5)
    }) {
        let employer = all
            .iter()
            .find(|document| document.id == link.document_id)
            .and_then(|document| document.issuer.clone())
            .unwrap_or_else(|| "Your employer".into());
        needs.push(AttentionItem {
            id: format!(
                "pay-missing:{}:{}",
                link.document_id,
                minor_units(link.amount)
            ),
            severity: Severity::Attention,
            item: Item::PayMissing {
                document_id: link.document_id.clone(),
                employer,
                date: link.date,
                amount: link.amount,
                account_id: link.account_id.clone(),
            },
        });
    }
    for year in &documents.years {
        for prediction in &year.predictions {
            let differs = prediction.boxes.iter().filter(|item| item.differs).count();
            if let (Some(w2), true) = (&prediction.w2, differs > 0) {
                needs.push(AttentionItem {
                    id: format!("w2-differs:{w2}"),
                    severity: Severity::Attention,
                    item: Item::W2Differs {
                        document_id: w2.clone(),
                        employer: prediction.employer.clone(),
                        tax_year: year.year,
                        boxes: differs,
                    },
                });
            }
        }
    }
    needs
}

#[cfg(test)]
mod tests;
