use serde_json::json;

use super::*;
use crate::documents::{Field, PayDeposit};
use crate::transaction_policy::{Classification, Mark};

fn day(value: &str) -> NaiveDate {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
}

fn row(
    id: &str,
    account: &str,
    date: &str,
    merchant: &str,
    amount: f64,
    kind: TransactionKind,
) -> Transaction {
    let mut value = json!({
        "id": id, "merchant": merchant, "category": "Income", "date": date,
        "amount": amount, "account": "Example", "accountId": account, "pending": false,
    });
    value["classification"] = serde_json::to_value(Classification {
        mark: Mark::Initial,
        spending: false,
        kind,
        credit: false,
        zelle: false,
        others_spending: false,
    })
    .unwrap();
    serde_json::from_value(value).unwrap()
}

fn account(id: &str, kind: &str, institution: &str, mask: Option<&str>) -> Account {
    Account {
        id: id.into(),
        name: id.into(),
        institution: institution.into(),
        r#type: kind.into(),
        mask: mask.map(str::to_owned),
        tax_treatment: Some(
            if kind == "retirement" {
                "taxFree"
            } else {
                "taxable"
            }
            .into(),
        ),
        ..Account::default()
    }
}

fn field(key: &str, amount: Option<f64>, ytd: Option<f64>) -> Field {
    Field {
        key: key.into(),
        label: key.into(),
        amount,
        ytd,
        ..Field::default()
    }
}

fn document(id: &str, kind: Kind, form: &str, issuer: &str, year: i32, date: &str) -> Document {
    Document {
        id: format!("{id:0>64}"),
        file_name: format!("{id}.pdf"),
        media_type: "application/pdf".into(),
        size: 1,
        imported_at: "2026-10-15T00:00:00Z".into(),
        kind,
        form: Some(form.into()),
        corrected: false,
        issuer: Some(issuer.into()),
        tax_year: Some(year),
        date: Some(date.into()),
        period_start: None,
        period_end: None,
        account_id: None,
        mask: None,
        fields: Vec::new(),
        deposits: Vec::new(),
        checks: Vec::new(),
        statement_rows: None,
        statement_csv: None,
        statement_file_id: None,
        reviewed: false,
        person: None,
        unreadable: None,
        reader: 0,
        summary: None,
    }
}

fn payslip(id: &str, date: &str, net: f64, mask: &str, ytd: [f64; 7]) -> Document {
    let [gross, pretax, espp, federal, social, medicare, state] = ytd;
    Document {
        fields: vec![
            field("gross", None, Some(gross)),
            field("net", Some(net), None),
            field("pretax401k", Some(200.0), Some(pretax)),
            field("espp", Some(200.0), Some(espp)),
            field("federalWithholding", None, Some(federal)),
            field("socialSecurityTax", None, Some(social)),
            field("medicareTax", None, Some(medicare)),
            field("stateWithholding", None, Some(state)),
        ],
        deposits: vec![PayDeposit {
            mask: Some(mask.into()),
            amount: net,
        }],
        ..document(
            id,
            Kind::Payslip,
            "Pay statement",
            "Example Services Group Inc",
            2026,
            date,
        )
    }
}

fn run(
    documents: &[Document],
    transactions: &[Transaction],
    accounts: &[Account],
    today: &str,
) -> Documents {
    super::documents(
        Inputs {
            documents,
            transactions,
            accounts,
            filing_status: Some("single"),
        },
        day(today),
    )
}

fn accounts() -> Vec<Account> {
    vec![
        account("cash", "cash", "Example Bank", Some("1234")),
        account("broker", "brokerage", "Example Brokerage", Some("2345")),
        account("roth", "retirement", "Example Brokerage", Some("3456")),
    ]
}

#[test]
fn a_pay_statements_deposit_is_found_in_the_account_it_names_or_raised_when_missing() {
    let documents = vec![
        payslip(
            "a",
            "2026-06-19",
            2_500.0,
            "1234",
            [16_000.0, 600.0, 600.0, 2_000.0, 992.0, 232.0, 800.0],
        ),
        payslip(
            "b",
            "2026-07-03",
            2_500.0,
            "1234",
            [20_000.0, 800.0, 800.0, 2_500.0, 1_240.0, 290.0, 1_000.0],
        ),
        // Paid to an account Brief doesn't track: noted, never raised.
        payslip(
            "c",
            "2026-07-17",
            100.0,
            "9999",
            [20_000.0, 800.0, 800.0, 2_500.0, 1_240.0, 290.0, 1_000.0],
        ),
    ];
    let transactions = vec![
        // Arrived a day early; the same amount in another account doesn't count.
        row(
            "pay",
            "cash",
            "2026-06-18",
            "EXAMPLE PAYROLL DEPOSIT",
            2_500.0,
            TransactionKind::Income,
        ),
        row(
            "elsewhere",
            "broker",
            "2026-07-03",
            "Transfer",
            2_500.0,
            TransactionKind::Transfer,
        ),
    ];
    let result = run(&documents, &transactions, &accounts(), "2026-07-20");
    let link = |id: &str| {
        result
            .pay
            .iter()
            .find(|link| link.document_id.ends_with(id))
            .unwrap()
    };
    assert_eq!(link("a").transaction_id.as_deref(), Some("pay"));
    assert_eq!(link("b").transaction_id, None);
    assert_eq!(link("c").account_id, None);
    let needs = super::needs(&result, &documents, day("2026-07-20"));
    assert_eq!(needs.len(), 1);
    assert!(
        matches!(&needs[0].item, super::super::attention::Item::PayMissing { date, .. } if *date == day("2026-07-03"))
    );
}

#[test]
fn the_latest_pay_statement_predicts_the_w2_and_a_differing_w2_is_raised() {
    let documents = vec![
        payslip(
            "a",
            "2026-07-03",
            1.0,
            "1234",
            [20_000.0, 800.0, 800.0, 2_500.0, 1_240.0, 290.0, 1_000.0],
        ),
        payslip(
            "b",
            "2026-09-11",
            1.0,
            "1234",
            [28_000.0, 1_200.0, 1_100.0, 3_500.0, 1_736.0, 406.0, 1_400.0],
        ),
    ];
    let year = &run(&documents, &[], &accounts(), "2026-10-15").years[0];
    let prediction = &year.predictions[0];
    assert!(prediction.from_document.ends_with('b'));
    let predicted = |key: &str| {
        prediction
            .boxes
            .iter()
            .find(|item| item.key == key)
            .unwrap()
            .predicted
    };
    // Box 1 leaves out the pre-tax 401(k); Social Security and Medicare wages don't.
    assert_eq!(predicted("box1"), 26_800.0);
    assert_eq!(predicted("box3"), 28_000.0);
    assert_eq!(predicted("box12:D"), 1_200.0);

    let mut w2 = document(
        "w2",
        Kind::TaxForm,
        "W-2",
        "Example Services Group",
        2026,
        "2027-01-31",
    );
    w2.fields = vec![
        field("box1", Some(26_800.0), None),
        field("box2", Some(3_400.0), None),
    ];
    let mut all = documents;
    all.push(w2);
    let result = run(&all, &[], &accounts(), "2027-02-01");
    let year = result.years.iter().find(|year| year.year == 2026).unwrap();
    assert!(year.predictions[0]
        .w2
        .as_deref()
        .is_some_and(|id| id.ends_with("w2")));
    // Every employer's W-2 is in, so wages come from it.
    assert_eq!(year.income.as_ref().unwrap().wages_from, "w2");
    let differs = year.predictions[0]
        .boxes
        .iter()
        .filter(|item| item.differs)
        .map(|item| item.key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(differs, ["box2"]);
    let needs = super::needs(&result, &all, day("2027-02-01"));
    assert!(needs.iter().any(|need| matches!(
        &need.item,
        super::super::attention::Item::W2Differs { boxes: 1, .. }
    )));
}

#[test]
fn last_years_contractor_pay_after_this_day_is_what_may_still_come() {
    let transactions = vec![
        row(
            "spring",
            "cash",
            "2025-04-02",
            "Example AI Sol EXAMPLE",
            1_500.0,
            TransactionKind::Income,
        ),
        row(
            "fall",
            "cash",
            "2025-11-17",
            "Example AI Sol EXAMPLE",
            2_200.0,
            TransactionKind::Income,
        ),
    ];
    let result = run(&[], &transactions, &accounts(), "2026-10-15");
    let last = result.years[1].income.as_ref().unwrap();
    assert_eq!(
        (last.self_employment, last.self_employment_later),
        (3_700.0, 2_200.0)
    );
}

#[test]
fn contractor_pay_carries_self_employment_tax_and_a_1099_nec_states_it() {
    let transactions = vec![
        row(
            "h1",
            "cash",
            "2026-04-02",
            "Example AI Sol EXAMPLE",
            1_500.0,
            TransactionKind::Income,
        ),
        row(
            "h2",
            "cash",
            "2026-09-17",
            "DIRECT DEP FUNDS RECVD Example AI Sol EXAMPLE",
            2_200.0,
            TransactionKind::Income,
        ),
        // A transfer from the user's own bank is no payer.
        row(
            "own",
            "cash",
            "2026-08-13",
            "DIRECT DEP FUNDS RECVD Example Bank Ext Trnsfr",
            5_000.0,
            TransactionKind::Income,
        ),
        row(
            "small",
            "cash",
            "2026-05-01",
            "Tutoring Sample",
            300.0,
            TransactionKind::Income,
        ),
        row(
            "int",
            "broker",
            "2026-06-30",
            "Interest",
            12.0,
            TransactionKind::Interest,
        ),
    ];
    let year = &run(&[], &transactions, &accounts(), "2026-10-15").years[0];
    let income = year.income.as_ref().unwrap();
    // Both payers' deposits, with or without a form: pay under the threshold is still taxable.
    assert_eq!(income.self_employment, 4_000.0);
    // 15.3% of 92.35%.
    assert_eq!(income.self_employment_tax, Some(565.18));
    // Less half the tax and the $16,100 standard deduction leaves nothing taxable.
    assert_eq!(income.taxable_income, Some(0.0));

    // A 1099-NEC's box 1 replaces what arrived from its payer.
    let mut nec = document(
        "nec",
        Kind::TaxForm,
        "1099-NEC",
        "Example AI Sol",
        2026,
        "2027-01-31",
    );
    nec.fields = vec![field("box1", Some(4_000.0), None)];
    let year = &run(&[nec], &transactions, &accounts(), "2026-10-15").years[0];
    assert_eq!(year.income.as_ref().unwrap().self_employment, 4_300.0);
}

fn w2(id: &str, form: &str, issuer: &str, boxes: &[(&str, f64)]) -> Document {
    Document {
        corrected: form == "W-2c",
        fields: boxes
            .iter()
            .map(|(key, amount)| field(key, Some(*amount), None))
            .collect(),
        ..document(id, Kind::TaxForm, form, issuer, 2026, "2027-01-31")
    }
}

fn wages(documents: &[Document]) -> (f64, f64, Vec<String>) {
    let result = run(documents, &[], &accounts(), "2026-10-15");
    let income = result.years[0].income.clone().unwrap();
    assert_eq!(income.wages_from, "w2");
    (income.wages, income.medicare_wages, result.superseded)
}

#[test]
fn a_corrected_w2_replaces_only_the_boxes_it_states() {
    let original = w2(
        "a",
        "W-2",
        "Example Robotics",
        &[("box1", 100_000.0), ("box2", 20_000.0), ("box5", 104_000.0)],
    );
    let correction = w2("b", "W-2c", "Example Robotics Inc", &[("box1", 98_000.0)]);
    assert_eq!(
        wages(&[original.clone(), correction]),
        (98_000.0, 104_000.0, vec![original.id])
    );
}

#[test]
fn two_scans_of_one_w2_count_once() {
    let boxes = [("box1", 100_000.0), ("box2", 20_000.0), ("box5", 104_000.0)];
    let pdf = w2("a", "W-2", "Example Robotics", &boxes);
    let photo = w2("b", "W-2", "Example Robotics", &boxes);
    assert_eq!(
        wages(&[pdf, photo.clone()]),
        (100_000.0, 104_000.0, vec![photo.id])
    );
}

#[test]
fn two_w2s_from_one_employer_both_count() {
    let first = w2(
        "a",
        "W-2",
        "Example Robotics",
        &[("box1", 60_000.0), ("box2", 9_000.0)],
    );
    let second = w2(
        "b",
        "W-2",
        "Example Robotics",
        &[("box1", 40_000.0), ("box2", 6_000.0)],
    );
    assert_eq!(wages(&[first, second]), (100_000.0, 0.0, Vec::new()));
}

#[test]
fn an_employer_seen_only_in_deposits_is_named_not_counted_as_no_wages() {
    let transactions = vec![row(
        "pay",
        "cash",
        "2026-09-15",
        "Example Corp PAYROLL",
        2_000.0,
        TransactionKind::Income,
    )];
    let year = &run(&[], &transactions, &accounts(), "2026-10-15").years[0];
    let income = year.income.as_ref().unwrap();
    assert_eq!((income.wages, income.wages_from), (0.0, "payStatements"));
    assert_eq!(income.uncounted_employers.len(), 1);
}

#[test]
fn a_statement_confirms_each_transaction_it_lists_once() {
    let mut statement = document(
        "st",
        Kind::Statement,
        "Statement",
        "Example Bank",
        2026,
        "2026-01-22",
    );
    statement.account_id = Some("cash".into());
    statement.statement_csv = Some(
        "Date,Description,Amount\n12/30/2025,Venmo,-40.00\n01/08/2026,Transfer,19.00\n01/09/2026,Transfer,19.00\n"
            .into(),
    );
    let transactions = vec![
        // Posted two days after the statement's row.
        row(
            "venmo",
            "cash",
            "2026-01-01",
            "Venmo",
            -40.0,
            TransactionKind::Transfer,
        ),
        row(
            "t1",
            "cash",
            "2026-01-08",
            "Transfer",
            19.0,
            TransactionKind::Transfer,
        ),
        row(
            "t2",
            "cash",
            "2026-01-10",
            "Transfer",
            19.0,
            TransactionKind::Transfer,
        ),
        // Another account, and an amount the statement doesn't list.
        row(
            "other",
            "card",
            "2026-01-08",
            "Transfer",
            19.0,
            TransactionKind::Transfer,
        ),
        row(
            "extra",
            "cash",
            "2026-01-08",
            "Coffee",
            -4.5,
            TransactionKind::Expense,
        ),
    ];
    let result = run(&[statement], &transactions, &accounts(), "2026-10-15");
    let mut confirmed = result
        .evidence
        .iter()
        .map(|item| (item.transaction_id.as_str(), item.kind))
        .collect::<Vec<_>>();
    confirmed.sort();
    assert_eq!(
        confirmed,
        [
            ("t1", "statement"),
            ("t2", "statement"),
            ("venmo", "statement")
        ]
    );
}

#[test]
fn documents_say_how_long_to_keep_them() {
    let w2 = document("w2", Kind::TaxForm, "W-2", "Example", 2025, "2026-01-31");
    let roth = document("r", Kind::TaxForm, "5498", "Example", 2025, "2026-05-31");
    let result = run(&[w2, roth], &[], &accounts(), "2026-10-15");
    assert_eq!(result.keep[0].until, Some(day("2029-04-15")));
    assert_eq!(result.keep[1].until, None);
}

/// A pay statement for the period `start` to `end`, paid on `date`, with the period's gross,
/// 401(k) deferral, and federal withholding beside their year-to-date amounts.
fn pay_period(
    id: &str,
    (start, end, date): (&str, &str, &str),
    period: [f64; 3],
    ytd: [f64; 3],
) -> Document {
    let [gross, deferral, federal] = period;
    let [gross_ytd, deferral_ytd, federal_ytd] = ytd;
    Document {
        period_start: Some(start.into()),
        period_end: Some(end.into()),
        fields: vec![
            field("gross", Some(gross), Some(gross_ytd)),
            field("pretax401k", Some(deferral), Some(deferral_ytd)),
            field("federalWithholding", Some(federal), Some(federal_ytd)),
        ],
        ..document(
            id,
            Kind::Payslip,
            "Pay statement",
            "Example Employer",
            2026,
            date,
        )
    }
}

#[test]
fn pay_carries_to_december_from_the_latest_statement_and_its_cadence() {
    let earlier = pay_period(
        "a",
        ("2026-09-01", "2026-09-15", "2026-09-15"),
        [4_000.0, 400.0, 500.0],
        [68_000.0, 6_800.0, 8_500.0],
    );
    let latest = pay_period(
        "b",
        ("2026-09-16", "2026-09-30", "2026-09-30"),
        [4_000.0, 400.0, 500.0],
        [72_000.0, 7_200.0, 9_000.0],
    );
    let projections = pay_projections(2026, &[earlier, latest]).unwrap();
    assert_eq!(projections.len(), 1);
    let pay = &projections[0];
    // Twice a month: September 30 is the 18th of 24 periods, so six are left.
    assert_eq!((pay.period, pay.periods), (18, 24));
    assert_eq!(pay.document_id, format!("{:0>64}", "b"));
    assert_eq!(
        (pay.wages_to_date, pay.withheld_to_date),
        (64_800.0, 9_000.0)
    );
    assert_eq!(pay.projected_wages, 64_800.0 + 6.0 * 3_600.0);
    assert_eq!(pay.projected_withholding, 9_000.0 + 6.0 * 500.0);

    // Every two weeks, read by the period's length; a check on Oct 9 is the 21st of 26.
    let biweekly = pay_period(
        "c",
        ("2026-09-26", "2026-10-09", "2026-10-09"),
        [3_000.0, 0.0, 300.0],
        [63_000.0, 0.0, 6_300.0],
    );
    let pay = &pay_projections(2026, &[biweekly]).unwrap()[0];
    assert_eq!((pay.period, pay.periods), (21, 26));
    assert_eq!(pay.projected_withholding, 6_300.0 + 5.0 * 300.0);

    // A statement without its period can't be carried forward: unavailable, never partial.
    let undated = Document {
        period_start: None,
        ..pay_period(
            "d",
            ("2026-09-16", "2026-09-30", "2026-09-30"),
            [4_000.0, 400.0, 500.0],
            [72_000.0, 7_200.0, 9_000.0],
        )
    };
    assert_eq!(pay_projections(2026, &[undated]), None);
    // No pay statement this year is nothing to project.
    assert_eq!(pay_projections(2025, &[]), Some(Vec::new()));
}

#[test]
fn a_bonus_statement_counts_once_and_regular_pay_carries_forward() {
    let regular = pay_period(
        "a",
        ("2026-09-16", "2026-09-30", "2026-09-30"),
        [4_000.0, 0.0, 500.0],
        [72_000.0, 0.0, 9_000.0],
    );
    // A bonus paid with the same period's check, then without a period at all.
    let bonus = pay_period(
        "b",
        ("2026-09-16", "2026-09-30", "2026-09-30"),
        [20_000.0, 0.0, 4_400.0],
        [92_000.0, 0.0, 13_400.0],
    );
    let unperiod = Document {
        period_start: None,
        period_end: None,
        ..pay_period(
            "c",
            ("2026-09-16", "2026-09-30", "2026-09-30"),
            [20_000.0, 0.0, 4_400.0],
            [92_000.0, 0.0, 13_400.0],
        )
    };
    for one_off in [bonus, unperiod] {
        let pay = &pay_projections(2026, &[regular.clone(), one_off.clone()]).unwrap()[0];
        // The bonus is in the year so far; the six periods left are regular pay.
        assert_eq!(pay.document_id, one_off.id);
        assert_eq!(pay.projected_wages, 92_000.0 + 6.0 * 4_000.0);
        assert_eq!(pay.projected_withholding, 13_400.0 + 6.0 * 500.0);
    }
    // A raise carries forward once two of the last three statements show it.
    let raised = |id: &str, start: &str, end: &str, ytd: f64| {
        pay_period(
            id,
            (start, end, end),
            [5_000.0, 0.0, 600.0],
            [ytd, 0.0, 10_000.0],
        )
    };
    let older = pay_period(
        "d",
        ("2026-08-16", "2026-08-31", "2026-08-31"),
        [4_000.0, 0.0, 500.0],
        [60_000.0, 0.0, 9_000.0],
    );
    let pay = &pay_projections(
        2026,
        &[
            older,
            raised("e", "2026-09-01", "2026-09-15", 65_000.0),
            raised("f", "2026-09-16", "2026-09-30", 70_000.0),
        ],
    )
    .unwrap()[0];
    assert_eq!(pay.projected_wages, 70_000.0 + 6.0 * 5_000.0);
}

#[test]
fn a_statement_that_does_not_balance_is_not_projected_from() {
    let mut statement = pay_period(
        "a",
        ("2026-09-16", "2026-09-30", "2026-09-30"),
        [4_000.0, 400.0, 500.0],
        [72_000.0, 7_200.0, 9_000.0],
    );
    statement.checks = vec![crate::documents::Check {
        label: "This period".into(),
        passed: false,
    }];
    assert_eq!(pay_projections(2026, &[statement.clone()]), None);
    // Once the user has looked over every figure, it is what it says.
    statement.reviewed = true;
    assert!(pay_projections(2026, &[statement]).is_some());
}

#[test]
fn a_new_hires_partial_first_check_does_not_set_regular_pay() {
    let first = pay_period(
        "a",
        ("2026-09-01", "2026-09-15", "2026-09-15"),
        [2_000.0, 0.0, 200.0],
        [2_000.0, 0.0, 200.0],
    );
    let second = pay_period(
        "b",
        ("2026-09-16", "2026-09-30", "2026-09-30"),
        [4_000.0, 0.0, 500.0],
        [6_000.0, 0.0, 700.0],
    );
    let pay = &pay_projections(2026, &[first, second]).unwrap()[0];
    assert_eq!(pay.projected_wages, 6_000.0 + 6.0 * 4_000.0);
    assert_eq!(pay.projected_withholding, 700.0 + 6.0 * 500.0);
}

#[test]
fn last_years_contractor_pay_arriving_early_this_year_is_not_still_to_come() {
    let pay = |id: &str, date: &str, payer: &str, amount: f64| {
        row(id, "cash", date, payer, amount, TransactionKind::Income)
    };
    let transactions = vec![
        // Last year's October 17 check came on October 13 this year.
        pay("last", "2025-10-17", "Example AI Sol EXAMPLE", 1_000.0),
        pay("this", "2026-10-13", "Example AI Sol EXAMPLE", 1_000.0),
        // Last year's October 13 check from another payer hasn't come yet.
        pay("late", "2025-10-13", "Sample Design Studio", 500.0),
    ];
    let result = run(&[], &transactions, &accounts(), "2026-10-15");
    let last = result.years[1].income.as_ref().unwrap();
    assert_eq!(last.self_employment_later, 500.0);
}
