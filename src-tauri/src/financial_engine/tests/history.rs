//! Net worth and account history reconstruction, and the statements that extend it.
use super::*;

#[test]
fn stock_plan_history_includes_zero_before_the_first_acquisition() {
    assert_eq!(
        holding_history(
            vec![Acquisition {
                date: "2026-09-08".into(),
                quantity: Decimal::from(2),
            }],
            &[
                ("2026-09-07".into(), Decimal::from(10)),
                ("2026-09-08".into(), Decimal::from(11)),
            ],
        ),
        vec![
            ("2026-09-07".into(), Decimal::ZERO),
            ("2026-09-08".into(), Decimal::from(22)),
        ]
    );
}

#[test]
fn reconstructs_net_worth_from_cash_transactions_and_investment_history() {
    let mut sync = sync();
    sync.plaid
        .transaction_history_start
        .insert("cash".into(), "2026-09-07".into());
    sync.snaptrade.balance_history.insert(
        "brokerage".into(),
        vec![
            json!({ "date": "2026-09-07", "total_value": 180 }),
            json!({ "date": "2026-09-08", "total_value": 190 }),
        ],
    );
    let snapshot = project_json(
        &sync,
        &BTreeMap::new(),
        DateTime::parse_from_rfc3339("2026-09-09T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc),
    )
    .unwrap();
    assert_eq!(
        snapshot["netWorthHistory"],
        json!([
            { "date": "2026-09-07", "value": 285.24 },
            { "date": "2026-09-08", "value": 290.11 },
            { "date": "2026-09-09", "value": 300.22 }
        ])
    );
    assert_eq!(
        snapshot["accountBalanceHistory"][0],
        json!({
            "accountId": "plaid:cash",
            "name": "Checking",
            "institution": "Bank",
            "currentValue": 100.11,
            "historySource": "transaction-derived",
            "historyStart": "2026-09-07",
            "performanceMethod": "value-only",
            "points": [
                { "date": "2026-09-07", "value": 105.24, "netDeposits": null, "sp500": null, "marketChange": null, "marketChangePct": null },
                { "date": "2026-09-08", "value": 100.11, "netDeposits": null, "sp500": null, "marketChange": null, "marketChangePct": null },
                { "date": "2026-09-09", "value": 100.11, "netDeposits": null, "sp500": null, "marketChange": null, "marketChangePct": null }
            ]
        })
    );
    assert_eq!(
        snapshot["observedNetWorthHistory"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(snapshot["netWorthHistoryEstimated"], true);
}

#[test]
fn cash_and_complete_positions_replace_a_lagging_reported_total() {
    let mut input = sync();
    input.snaptrade.accounts[0]["balance"]["total"]["amount"] = json!(300);
    input.snaptrade.cash_balances.insert(
        "brokerage".into(),
        vec![json!({ "currency": { "code": "USD" }, "cash": 50 })],
    );
    input.snaptrade.positions.insert("brokerage".into(), vec![
        json!({ "units": 2, "price": 100, "currency": "USD", "instrument": { "kind": "stock", "symbol": "TEST" } }),
        json!({ "units": 5, "price": 10, "currency": "USD", "cash_equivalent": true, "instrument": { "kind": "mutualfund", "symbol": "CASH" } }),
    ]);
    let snapshot = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    assert_eq!(snapshot["netWorth"], 350.11);
    assert_eq!(snapshot["accounts"][2]["value"], 250.0);
    assert_eq!(snapshot["accounts"][2]["cashValue"], 50.0);
    assert_eq!(snapshot["accounts"][2]["investedValue"], 200.0);
    assert_eq!(
        snapshot["accounts"][2]["balanceSource"],
        "cash-and-positions"
    );

    input.snaptrade.accounts[0]["balance"]["total"]["amount"] = json!(500);
    let discrepancy = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    assert_eq!(discrepancy["accounts"][2]["value"], 250.0);
    assert_eq!(discrepancy["accounts"][2]["reportedBalance"], 500.0);

    input.snaptrade.accounts[0]["balance"]["total"] = json!({});
    let without_reported = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    assert_eq!(without_reported["accounts"][2]["value"], 250.0);
    assert!(without_reported["accounts"][2]["reportedBalance"].is_null());

    input.snaptrade.positions.get_mut("brokerage").unwrap().push(json!({
        "units": 1, "price": 10, "currency": "USD", "instrument": { "kind": "option", "symbol": "OPT" }
    }));
    let fallback = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    assert_eq!(fallback["netWorth"], 100.11);
    assert!(fallback["accounts"][2]["value"].is_null());
    assert!(fallback["accounts"][2]["cashValue"].is_null());
    assert!(fallback["accounts"][2]["investedValue"].is_null());
    assert_eq!(fallback["accounts"][2]["balanceSource"], "unavailable");
    assert_eq!(fallback["netWorthIncomplete"], true);
}

#[test]
fn stale_brokerage_sync_does_not_save_a_false_daily_observation() {
    let mut input = sync();
    input.snaptrade.accounts[0]["sync_status"]["holdings"]["last_successful_sync"] =
        json!("2026-09-08T12:00:00Z");
    let snapshot = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    assert_eq!(snapshot["netWorthProvisional"], true);
    assert_eq!(snapshot["observedNetWorthHistory"], json!([]));
    assert!(snapshot["netWorthHistory"]
        .as_array()
        .unwrap()
        .iter()
        .all(|point| point["date"] != "2026-09-09"));
}

#[test]
fn reconstructs_credit_history_as_a_negative_liability() {
    let mut sync = sync();
    sync.plaid.accounts.push(json!({
        "account_id": "card", "name": "Card", "institution_name": "Bank", "type": "credit",
        "balances": { "current": 250, "iso_currency_code": "USD" }
    }));
    sync.plaid.transactions.push(json!({
        "transaction_id": "purchase", "account_id": "card", "amount": 40,
        "name": "Purchase", "pending": false, "date": "2026-09-08"
    }));
    sync.plaid
        .transaction_history_start
        .insert("card".into(), "2026-09-07".into());

    let snapshot = project_json(
        &sync,
        &BTreeMap::new(),
        DateTime::parse_from_rfc3339("2026-09-09T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc),
    )
    .unwrap();
    let history = snapshot["accountBalanceHistory"]
        .as_array()
        .unwrap()
        .iter()
        .find(|history| history["accountId"] == "plaid:card")
        .unwrap();
    assert_eq!(history["currentValue"], -250.0);
    assert_eq!(
        history["points"],
        json!([
            { "date": "2026-09-07", "value": -210.0, "netDeposits": null, "sp500": null, "marketChange": null, "marketChangePct": null },
            { "date": "2026-09-08", "value": -250.0, "netDeposits": null, "sp500": null, "marketChange": null, "marketChangePct": null },
            { "date": "2026-09-09", "value": -250.0, "netDeposits": null, "sp500": null, "marketChange": null, "marketChangePct": null }
        ])
    );
}

fn point(date: &str, value: f64) -> Point {
    Point {
        date: date.into(),
        value,
    }
}

/// A value-only performance series.
fn series(id: &str, source: &str, points: &[(&str, f64)]) -> Performance {
    Performance {
        account_id: id.into(),
        name: id.into(),
        institution: "Synthetic".into(),
        current_value: 0.0,
        history_start: None,
        performance_method: Some("value-only".into()),
        history_source: Some(source.into()),
        points: points
            .iter()
            .map(|(date, value)| PerformancePoint {
                date: (*date).into(),
                value: *value,
                ..Default::default()
            })
            .collect(),
    }
}

#[test]
fn transfers_on_skipped_brokerage_days_leave_net_worth_unchanged() {
    let point = |date: &str, value: i64| (date.to_string(), Decimal::from(value));
    // The brokerage reports every other day; the 500 withdrawal lands on a skipped day.
    let brokerage = series(
        "snaptrade:brokerage",
        "provider-estimated",
        &[("2026-09-01", 1000.0), ("2026-09-03", 510.0)],
    );
    let savings = vec![
        point("2026-09-01", 200),
        point("2026-09-02", 700),
        point("2026-09-03", 700),
    ];
    let flows = BTreeMap::from([(
        "snaptrade:brokerage".to_string(),
        BTreeMap::from([("2026-09-02".to_string(), Decimal::from(-500))]),
    )]);

    assert_eq!(
        reconstructed_net_worth_history(
            vec![savings.clone()],
            std::slice::from_ref(&brokerage),
            &flows
        ),
        vec![
            point("2026-09-01", 1200),
            point("2026-09-02", 1200),
            point("2026-09-03", 1210),
        ]
    );
    // Without known flows, the stale brokerage balance double-counts the transfer.
    assert_eq!(
        reconstructed_net_worth_history(vec![savings], &[brokerage], &BTreeMap::new())[1],
        point("2026-09-02", 1700)
    );
}

#[test]
fn totals_start_at_the_earliest_account_history() {
    let point = |date: &str, value: i64| (date.to_string(), Decimal::from(value));
    let checking = vec![
        point("2026-09-01", 100),
        point("2026-09-02", 100),
        point("2026-09-03", 120),
    ];
    // The card's history starts later; it counts from its first point.
    let card = vec![point("2026-09-02", -30), point("2026-09-03", -40)];
    assert_eq!(
        combine_value_histories(&[checking.clone(), card]),
        vec![
            point("2026-09-01", 100),
            point("2026-09-02", 70),
            point("2026-09-03", 80),
        ]
    );
    // Today's value alone says nothing about the past, so there is no total.
    assert!(combine_value_histories(&[checking, vec![point("2026-09-03", -40)]]).is_empty());
}

#[test]
fn the_last_point_on_or_before_a_date_is_the_one_a_reverse_scan_finds() {
    let sorted = ["2026-09-01", "2026-09-03", "2026-09-03", "2026-09-05"];
    let unsorted = ["2026-09-03", "2026-09-01", "2026-09-05", "2026-09-02"];
    for points in [sorted, unsorted] {
        let in_order = points.is_sorted();
        for day in 0..7 {
            let date = format!("2026-09-{day:02}");
            let found = last_on_or_before(&points, in_order, &date, |point| point)
                .map(|point| point as *const &str);
            let scanned = points
                .iter()
                .rev()
                .find(|point| **point <= date.as_str())
                .map(|point| point as *const &str);
            assert_eq!(found, scanned, "{date}");
        }
    }
}

#[test]
fn combined_brokerages_start_at_the_earliest_account_history() {
    let older = series(
        "snaptrade:older",
        "provider-estimated",
        &[
            ("2026-09-01", 100.0),
            ("2026-09-02", 110.0),
            ("2026-09-03", 120.0),
        ],
    );
    let newer = series(
        "snaptrade:newer",
        "provider-estimated",
        &[("2026-09-02", 50.0), ("2026-09-04", 60.0)],
    );
    let values = |accounts: &[Performance]| {
        combined_performance(accounts)[0]
            .points
            .iter()
            .map(|point| (point.date.clone(), point.value))
            .collect::<Vec<_>>()
    };
    // Each account counts from its first point and carries its last value across skipped days.
    assert_eq!(
        values(&[older.clone(), newer]),
        [
            ("2026-09-01".to_string(), 100.0),
            ("2026-09-02".to_string(), 160.0),
            ("2026-09-03".to_string(), 170.0),
            ("2026-09-04".to_string(), 180.0),
        ]
    );
    // An account without history would enter as a jump, so only shared dates are summed.
    let unknown = series("snaptrade:unknown", "unavailable", &[("2026-09-03", 40.0)]);
    assert_eq!(
        values(&[older, unknown]),
        [("2026-09-03".to_string(), 160.0)]
    );
}

#[test]
fn a_known_cash_balance_splits_a_day_into_cash_and_securities() {
    let mut record = series(
        "snaptrade:brokerage",
        "estimated",
        &[("2026-09-01", 1_000.0), ("2026-09-02", 940.0)],
    );
    // Only the second day's cash is known; the first stays a total.
    split_cash(&mut record, |date| {
        (date == "2026-09-02").then(|| Decimal::from(100))
    });
    let parts = record
        .points
        .iter()
        .map(|point| (point.cash, point.invested))
        .collect::<Vec<_>>();
    assert_eq!(parts, [(None, None), (Some(100.0), Some(840.0))]);
}

/// The fixture's brokerage, paid a dividend, records 10 EXM shares a stock plan allocated on
/// 2026-09-08 at a close of 110. With `plan`, a connected stock plan holds them at a cost of 900.
fn allocated_elsewhere(plan: bool) -> ProviderSync {
    let mut sync = sync();
    sync.snaptrade.activity_complete = true;
    sync.snaptrade.activities.insert(
        "brokerage".into(),
        vec![
            json!({ "id": "dividend", "type": "DIVIDEND", "amount": 5, "trade_date": "2026-09-06" }),
            json!({
                "id": "allocation", "type": "TRANSFER", "amount": 0, "units": 10,
                "trade_date": "2026-09-08", "description": "Allocate shares for 1",
                "symbol": { "symbol": "EXM" }
            }),
        ],
    );
    sync.security_history.insert(
        "EXM".into(),
        vec![
            json!({ "date": "2026-09-06", "value": 100 }),
            json!({ "date": "2026-09-08", "value": 110 }),
        ],
    );
    if plan {
        sync.plaid.investment_accounts.push(json!({
            "account_id": "plan", "name": "Stock Plan", "institution_name": "Broker", "type": "investment",
            "subtype": "stock plan", "balances": { "current": "1100", "iso_currency_code": "USD" }
        }));
        sync.plaid.holdings.push(json!({
            "account_id": "plan", "security_id": "exm", "quantity": "10", "institution_price": "110",
            "institution_value": "1100", "cost_basis": "900", "iso_currency_code": "USD"
        }));
        sync.plaid.securities.push(json!({
            "security_id": "exm", "ticker_symbol": "EXM", "name": "Example", "type": "equity",
            "iso_currency_code": "USD"
        }));
    }
    sync
}

/// Each day's net deposits in an account's performance.
fn deposits(snapshot: &Value, account: &str) -> Vec<(String, f64)> {
    snapshot["brokeragePerformance"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["accountId"] == account)
        .unwrap()["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| {
            (
                point["date"].as_str().unwrap().to_owned(),
                point["netDeposits"].as_f64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn allocated_shares_are_a_deposit_once_into_the_account_holding_them() {
    let snapshot = project_json(
        &allocated_elsewhere(true),
        &BTreeMap::new(),
        projection_time(),
    )
    .unwrap();
    // The brokerage that recorded the allocation never held the shares, so its own records
    // rebuild it and nothing was deposited there.
    let brokerage = snapshot["brokeragePerformance"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["accountId"] == "snaptrade:brokerage")
        .unwrap();
    assert_eq!(brokerage["historySource"], "estimated");
    let untouched = ["2026-09-06", "2026-09-07", "2026-09-08", "2026-09-09"]
        .map(|date| (date.to_string(), 200.11));
    assert_eq!(deposits(&snapshot, "snaptrade:brokerage"), untouched);
    // The plan deposited what the shares cost, so the purchase discount is a gain.
    assert_eq!(
        deposits(&snapshot, "plaid:plan"),
        [
            ("2026-09-06".to_string(), 0.0),
            ("2026-09-08".to_string(), 900.0),
            ("2026-09-09".to_string(), 900.0)
        ]
    );
    assert_eq!(
        deposits(&snapshot, "total").last().unwrap(),
        &("2026-09-09".to_string(), 1_100.11)
    );
    assert!(!snapshot["syncWarnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().starts_with("Allocated shares")));

    // Shares no connected account holds are no one's deposit, and the refresh says so.
    let unconnected = project_json(
        &allocated_elsewhere(false),
        &BTreeMap::new(),
        projection_time(),
    )
    .unwrap();
    assert_eq!(deposits(&unconnected, "snaptrade:brokerage"), untouched);
    assert!(unconnected["syncWarnings"]
        .as_array()
        .unwrap()
        .contains(&json!(
            "Allocated shares no connected account holds aren't counted"
        )));

    // A brokerage holding the allocated shares keeps them as its deposit, at that day's close.
    let mut held = allocated_elsewhere(false);
    held.snaptrade.positions.insert(
        "brokerage".into(),
        vec![json!({
            "units": 10, "price": 110, "currency": "USD",
            "instrument": { "kind": "stock", "symbol": "EXM" }
        })],
    );
    let held = project_json(&held, &BTreeMap::new(), projection_time()).unwrap();
    assert_eq!(
        deposits(&held, "snaptrade:brokerage").last().unwrap(),
        &("2026-09-09".to_string(), 1_300.11)
    );
}

#[test]
fn allocated_shares_count_as_deposits_at_that_days_close() {
    let activity = |value: Value| serde_json::from_value::<SnapActivity>(value).unwrap();
    let activities = [
        activity(json!({
            "type": "TRANSFER", "amount": 0, "units": 10, "trade_date": "2026-06-23",
            "description": "ALLOCATE SHARES FOR 1", "symbol": { "symbol": "EXM" },
        })),
        activity(json!({ "type": "CONTRIBUTION", "amount": 500, "trade_date": "2026-06-24" })),
        // No close for this ticker, so the allocation is left out rather than guessed.
        activity(json!({
            "type": "TRANSFER", "amount": 0, "units": 3, "trade_date": "2026-06-25",
            "description": "Allocate shares for 2", "symbol": { "symbol": "UNPRICED" },
        })),
    ];
    let close = |ticker: &str, date: &str| {
        (ticker == "EXM" && date >= "2026-06-22").then(|| Decimal::new(1_250, 1))
    };
    assert_eq!(
        external_flows(&activities, &close),
        BTreeMap::from([
            ("2026-06-23".to_string(), Decimal::from(1_250)),
            ("2026-06-24".to_string(), Decimal::from(500)),
        ])
    );
}

#[test]
fn flow_points_fill_only_bounded_gaps() {
    let point = |date: &str, value: i64| (date.to_string(), Decimal::from(value));
    let flows = BTreeMap::from([
        ("2026-08-31".to_string(), Decimal::from(50)),
        ("2026-09-01".to_string(), Decimal::from(25)),
        ("2026-09-02".to_string(), Decimal::from(100)),
        ("2026-09-03".to_string(), Decimal::from(-40)),
        ("2026-09-06".to_string(), Decimal::from(10)),
    ]);
    assert_eq!(
        with_flow_points(
            vec![point("2026-09-01", 300), point("2026-09-04", 400)],
            &flows,
        ),
        vec![
            point("2026-09-01", 300),
            point("2026-09-02", 400),
            point("2026-09-03", 360),
            point("2026-09-04", 400),
        ]
    );
}

#[test]
fn transfers_posting_on_different_days_count_once_in_net_worth() {
    // The policy pairs the legs (`transaction_policy` tests which); history reads its pairs.
    let leg =
        |id: &str, pair: Option<&str>, account: &str, posted: &str, amount: f64| Transaction {
            id: id.into(),
            account_id: Some(account.into()),
            date: "2026-09-01".into(),
            posted_on: Some(posted.into()),
            amount,
            transfer_pair_id: pair.map(Into::into),
            ..Transaction::default()
        };
    let transactions = vec![
        // A card payment credits the card two days before the bank debit posts.
        leg("card", Some("bank"), "plaid:card", "2026-09-02", 100.0),
        leg("bank", Some("card"), "plaid:bank", "2026-09-04", -100.0),
        // Same-day legs need nothing, a pair with an untracked account counts nothing early,
        // and an unpaired leg is a movement of its own.
        leg("out", Some("in"), "plaid:bank", "2026-09-05", -40.0),
        leg("in", Some("out"), "snaptrade:brokerage", "2026-09-05", 40.0),
        leg("external", Some("sweep"), "plaid:other", "2026-09-08", 60.0),
        leg("sweep", Some("external"), "plaid:bank", "2026-09-09", -60.0),
        leg("alone", None, "plaid:bank", "2026-09-10", -70.0),
    ];
    let tracked = ["plaid:card", "plaid:bank", "snaptrade:brokerage"]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    let in_transit = in_transit_transfers(&transactions, &tracked);
    assert_eq!(
        in_transit,
        BTreeMap::from([
            ("2026-09-02".to_string(), Decimal::from(100)),
            ("2026-09-03".to_string(), Decimal::from(100)),
        ])
    );

    let observed = [point("2026-09-03", 1100.0)];
    let estimated = vec![
        ("2026-09-01".to_string(), Decimal::from(1000)),
        ("2026-09-02".to_string(), Decimal::from(1100)),
        ("2026-09-04".to_string(), Decimal::from(1000)),
    ];
    let (history, _) = merged_net_worth_history(estimated, &observed, &in_transit);
    assert!(history.iter().all(|point| point.value == 1000.0));
}

fn statement_file(account_id: &str, csv: &str) -> crate::statements::StatementFile {
    crate::statements::StatementFile {
        id: crate::statements::content_id(csv.as_bytes()),
        account_id: account_id.into(),
        file_name: "statement.csv".into(),
        imported_at: "2026-09-09T11:00:00Z".into(),
        contents: csv.as_bytes().to_vec(),
        confirmed_rows: Default::default(),
        amounts: None,
    }
}

#[test]
fn statements_fill_plaid_history_before_its_first_transaction() {
    let mut input = sync();
    input.statements = vec![statement_file(
        "plaid:cash",
        "Date,Description,Type,Amount\n\
         09/08/2026,COFFEE,Debit Card,-5.13\n\
         09/01/2026,PAYROLL EXAMPLE,Direct Deposit,100.00\n\
         08/30/2026,ZELLE PAYMENT TO A FRIEND,Zelle Payment,-25.00\n",
    )];
    let value = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    let imported = value["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|transaction| {
            transaction["id"]
                .as_str()
                .unwrap()
                .starts_with("statement:")
        })
        .collect::<Vec<_>>();
    // Plaid reports from 09/08, so the statement's 09/08 purchase isn't added again.
    assert_eq!(imported.len(), 2);
    let payroll = imported
        .iter()
        .find(|row| row["amount"] == json!(100.0))
        .unwrap();
    assert_eq!(payroll["accountId"], "plaid:cash");
    assert_eq!(payroll["account"], "Checking");
    assert_eq!(payroll["category"], "Income");
    assert_eq!(payroll["categoryDetail"], "INCOME_WAGES");
    assert_eq!(payroll["postedOn"], "2026-09-01");
    let zelle = imported
        .iter()
        .find(|row| row["amount"] == json!(-25.0))
        .unwrap();
    assert_eq!(zelle["category"], "Payments To People");
    // The reconstructed balance now reaches back to the statement's first day.
    let history = value["accountBalanceHistory"]
        .as_array()
        .unwrap()
        .iter()
        .find(|history| history["accountId"] == "plaid:cash")
        .unwrap();
    assert_eq!(history["points"][0]["date"], "2026-08-30");
    assert_eq!(history["points"][0]["value"], json!(5.24));
}

#[test]
fn balance_history_stops_at_a_gap_in_statements() {
    let mut input = sync();
    input.statements = vec![
        statement_file(
            "plaid:cash",
            "Date,Description,Amount\n08/30/2026,CAFE,-10.00\n08/01/2026,MARKET,-20.00\n",
        ),
        // Seven months before the next statement begins, with nothing in between.
        statement_file(
            "plaid:cash",
            "Date,Description,Amount\n01/20/2026,BOOKS,-30.00\n01/05/2026,DEPOSIT,40.00\n",
        ),
    ];
    let value = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    let history = value["accountBalanceHistory"]
        .as_array()
        .unwrap()
        .iter()
        .find(|history| history["accountId"] == "plaid:cash")
        .unwrap();
    assert_eq!(history["points"][0]["date"], "2026-08-01");
    // The unchained rows stay in the ledger.
    let dates = value["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["date"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(dates.contains(&"2026-01-05") && dates.contains(&"2026-01-20"));
}

#[test]
fn an_old_statement_trade_keeps_the_rebuilt_history() {
    let mut input = rebuilt_brokerage();
    input.statements = vec![statement_file(
        "snaptrade:brokerage",
        "Activity/Trade Date,Activity Type,Description,Symbol,Quantity #,Price $,Amount $,Commission\n\
         03/02/2020,Bought,TEST SECURITY,TEST,5,10.00,-50.00,0\n",
    )];
    let value = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    let account = &value["brokeragePerformance"][1];
    assert_eq!(account["historySource"], "estimated");
    assert_eq!(account["points"][0]["date"], "2026-09-06");
    // It still feeds the account's trades.
    assert!(value["trades"]
        .as_array()
        .unwrap()
        .iter()
        .any(|trade| trade["date"] == "2020-03-02"));
}

#[test]
fn a_statement_row_plaid_investments_reports_counts_once() {
    let mut input = sync();
    input.plaid.investment_accounts.push(json!({
        "account_id": "plan", "name": "Stock Plan", "institution_name": "Broker", "type": "investment",
        "subtype": "stock plan", "balances": { "current": "400", "iso_currency_code": "USD" }
    }));
    input.plaid.securities.push(json!({
        "security_id": "fund", "ticker_symbol": "FUND", "name": "Synthetic Fund", "type": "etf",
        "iso_currency_code": "USD"
    }));
    input.plaid.investment_transactions = vec![
        json!({ "investment_transaction_id": "fund-buy", "account_id": "plan", "security_id": "fund",
                "date": "2026-08-03", "name": "BUY FUND", "quantity": 2, "amount": 80, "price": 40,
                "type": "buy", "subtype": "buy", "iso_currency_code": "USD" }),
        json!({ "investment_transaction_id": "fund-dividend", "account_id": "plan", "security_id": "fund",
                "date": "2026-09-01", "name": "FUND DIVIDEND", "amount": -3, "type": "cash",
                "subtype": "dividend", "iso_currency_code": "USD" }),
    ];
    input.statements = vec![statement_file(
        "plaid:plan",
        "Activity/Trade Date,Activity Type,Description,Symbol,Quantity #,Price $,Amount $,Commission\n\
         09/01/2026,Dividend,SYNTHETIC FUND,FUND,,,3.00,0\n\
         08/03/2026,Bought,SYNTHETIC FUND,FUND,2,40.00,-80.00,0\n\
         07/01/2026,Dividend,SYNTHETIC FUND,FUND,,,1.00,0\n",
    )];
    let value = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    let buys = value["trades"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|trade| trade["accountId"] == "plaid:plan")
        .count();
    assert_eq!(buys, 1);
    let dividends = value["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["accountId"] == "plaid:plan" && row["category"] == "Dividend")
        .map(|row| row["date"].as_str().unwrap())
        .collect::<Vec<_>>();
    // Plaid reports from August; the July dividend only the statement has.
    assert_eq!(dividends, ["2026-09-01", "2026-07-01"]);
}

#[test]
fn investment_statements_add_trades_and_hide_rows_for_missing_accounts() {
    let mut input = sync();
    input.statements = vec![
        statement_file(
            "snaptrade:brokerage",
            "Activity/Trade Date,Activity Type,Description,Symbol,Quantity #,Price $,Amount $,Commission\n\
             08/14/2026,Qualified Dividend,EXAMPLE CORP,EXMP,,,2.10,0\n\
             08/03/2026,Sold,DEMO HOLDINGS,DEMO,-2,88.10,176.15,0.05\n\
             08/01/2026,Bought,SAMPLE FUND,SMPL,3,41.20,-123.60,0\n",
        ),
        statement_file("plaid:closed", "Date,Description,Amount\n03/02/2026,CAFE,-3.10\n"),
    ];
    let value = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    let trades = value["trades"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|trade| trade["accountId"] == "snaptrade:brokerage")
        .collect::<Vec<_>>();
    assert_eq!(trades.len(), 2);
    let sale = trades.iter().find(|trade| trade["type"] == "SELL").unwrap();
    assert_eq!(sale["units"], json!(2.0));
    assert_eq!(sale["amount"], json!(176.15));
    assert_eq!(sale["ticker"], "DEMO");
    let purchase = trades.iter().find(|trade| trade["type"] == "BUY").unwrap();
    assert_eq!(purchase["amount"], json!(-123.6));
    let transactions = value["transactions"].as_array().unwrap();
    assert!(transactions
        .iter()
        .any(|row| row["merchant"] == "Dividend · EXMP" && row["category"] == "Dividend"));
    assert!(transactions
        .iter()
        .any(|row| row["merchant"] == "Investment fee" && row["amount"] == json!(-0.05)));
    assert!(!transactions
        .iter()
        .any(|row| row["accountId"] == "plaid:closed"));
    assert!(value["syncWarnings"].as_array().unwrap().contains(&json!(
        "Statement history for an unavailable account is hidden"
    )));
}

#[test]
fn history_check_counts_only_material_gaps_between_estimates_and_observations() {
    let estimated = [
        ("2026-09-01".to_owned(), Decimal::from(10_000)),
        ("2026-09-02".to_owned(), Decimal::from(10_150)),
        ("2026-09-03".to_owned(), Decimal::from(12_000)),
        ("2026-09-04".to_owned(), Decimal::from(9_000)),
    ];
    let observed = [
        point("2026-09-01", 10_000.0),
        // $150 is under 2% of the value, so it is ordinary estimation noise.
        point("2026-09-02", 10_000.0),
        point("2026-09-03", 10_000.0),
        point("2026-09-05", 10_000.0),
    ];
    assert_eq!(
        serde_json::to_value(history_check(&estimated, &observed)).unwrap(),
        json!({
            "comparedDays": 3, "divergentDays": 1,
            "largestGap": 2_000.0, "largestGapDate": "2026-09-03"
        })
    );
    assert!(history_check(&estimated, &[]).is_none());
}

#[test]
fn an_observation_that_diverges_from_the_estimate_yields_to_it() {
    // A refresh saw the brokerage receive a transfer the bank hadn't yet sent.
    let estimated = vec![
        ("2026-09-01".to_owned(), Decimal::from(10_000)),
        ("2026-09-02".to_owned(), Decimal::from(10_000)),
        ("2026-09-03".to_owned(), Decimal::from(10_000)),
    ];
    let observed = [
        point("2026-09-01", 10_050.0),
        point("2026-09-02", 28_000.0),
        point("2026-09-04", 10_020.0),
    ];
    let (history, estimated) = merged_net_worth_history(estimated, &observed, &BTreeMap::new());
    assert_eq!(
        history
            .iter()
            .map(|point| (point.date.as_str(), point.value))
            .collect::<Vec<_>>(),
        [
            ("2026-09-01", 10_050.0),
            ("2026-09-02", 10_000.0),
            ("2026-09-03", 10_000.0),
            ("2026-09-04", 10_020.0),
        ]
    );
    assert!(estimated);
}

#[test]
fn a_withdrawal_at_a_stores_atm_is_cash_when_the_institution_says_so() {
    let mut input = sync();
    let plaid = |id: &str, amount: &str, date: &str, primary: &str, detailed: &str, code: Value| {
        json!({
            "transaction_id": id, "account_id": "cash", "amount": amount,
            "name": "EXAMPLE PHARMACY #0-XE10 1 MAIN ST SPRINGFIELD Location: CA",
            "merchant_name": "Example Pharmacy", "pending": false, "date": date,
            "payment_channel": "in store",
            "personal_finance_category": { "primary": primary, "detailed": detailed, "confidence_level": "HIGH" },
            "transaction_code": code
        })
    };
    let pharmacy = ("MEDICAL", "MEDICAL_PHARMACIES_AND_SUPPLEMENTS");
    input.plaid.transactions.extend([
        // The bank's statement types this one ATM; its descriptor names only the store.
        plaid(
            "typed",
            "203.75",
            "2026-09-08",
            pharmacy.0,
            pharmacy.1,
            Value::Null,
        ),
        // An institution that sends Plaid transaction codes says so itself.
        plaid(
            "coded",
            "60",
            "2026-09-08",
            pharmacy.0,
            pharmacy.1,
            json!("atm"),
        ),
        // The machine's own fee stays a fee, and a purchase nothing types stays a purchase.
        plaid(
            "fee",
            "3.5",
            "2026-09-08",
            "BANK_FEES",
            "BANK_FEES_ATM_FEES",
            json!("atm"),
        ),
        plaid(
            "bought",
            "18.4",
            "2026-09-08",
            pharmacy.0,
            pharmacy.1,
            json!("purchase"),
        ),
        // Money in at a machine is a deposit, never a withdrawal.
        plaid(
            "deposit",
            "-80",
            "2026-09-08",
            "TRANSFER_IN",
            "TRANSFER_IN_DEPOSIT",
            json!("atm"),
        ),
    ]);
    input.statements = vec![statement_file(
        "plaid:cash",
        "Date,Description,Type,Amount\n\
         09/08/2026,EXAMPLE PHARMACY #0-XE10 1 MAIN ST SPRINGFIELD,ATM,-203.75\n\
         09/08/2026,EXAMPLE PHARMACY 1 MAIN ST SPRINGFIELD,Debit Card,-18.40\n",
    )];
    let cards = crate::insights::benefits::Catalog::example();
    let snapshot = project(
        &input,
        &BTreeMap::new(),
        &cards,
        projection_time(),
        projection_time().date_naive(),
    )
    .unwrap();
    let found = |id: &str| {
        let transaction = snapshot
            .transactions
            .iter()
            .find(|transaction| transaction.id == id)
            .unwrap();
        let classification = crate::transaction_policy::classify(transaction, &cards);
        (
            transaction.category.as_str(),
            transaction.category_detail.as_deref(),
            classification.mark,
            classification.spending,
        )
    };
    use crate::transaction_policy::Mark;
    let withdrawal = (
        "Transfers",
        Some("TRANSFER_OUT_WITHDRAWAL"),
        Mark::Cash,
        false,
    );
    assert_eq!(found("typed"), withdrawal);
    assert_eq!(found("coded"), withdrawal);
    assert_eq!(found("fee").1, Some("BANK_FEES_ATM_FEES"));
    let bought = found("bought");
    assert_eq!((bought.1, bought.3), (Some(pharmacy.1), true));
    assert_eq!(found("deposit").1, Some("TRANSFER_IN_DEPOSIT"));
    let typed = snapshot
        .transactions
        .iter()
        .find(|transaction| transaction.id == "typed")
        .unwrap();
    // Still where it happened, by the store's name.
    assert_eq!(typed.merchant, "Example Pharmacy");
    assert_eq!(typed.subcategory.as_deref(), Some("Cash withdrawal"));
}

#[test]
fn an_issuers_merchant_details_reach_the_transactions_its_rows_describe() {
    let mut input = sync();
    input.statements = vec![statement_file(
        "plaid:cash",
        "Date,Description,Type,Amount,Address,City/State,Zip Code,Category\n\
         09/08/2026,COFFEE,Debit Card,-5.13,1 EXAMPLE ST,\"SAN JOSE\nCA\",95110,Restaurant-Bar & Café\n\
         09/01/2026,PAYROLL EXAMPLE,Direct Deposit,100.00,,,,\n\
         08/30/2026,EXAMPLE BOOKS,Debit Card,-12.00,2 SAMPLE AVE,\"AUSTIN\nTX\",78701,Merchandise & Supplies-Book Stores\n",
    )];
    let value = project_json(&input, &BTreeMap::new(), projection_time()).unwrap();
    let transactions = value["transactions"].as_array().unwrap();
    // Plaid's own purchase, which the statement row describes.
    let coffee = transactions
        .iter()
        .find(|row| {
            row["amount"] == json!(-5.13) && !row["id"].as_str().unwrap().starts_with("statement:")
        })
        .unwrap();
    assert_eq!(coffee["issuer"]["address"], "1 EXAMPLE ST");
    assert_eq!(coffee["issuer"]["category"], "Restaurant-Bar & Café");
    // A row Plaid never reported carries its own.
    let books = transactions
        .iter()
        .find(|row| row["amount"] == json!(-12.0))
        .unwrap();
    assert_eq!(books["issuer"]["city"], "AUSTIN");
    let payroll = transactions
        .iter()
        .find(|row| row["amount"] == json!(100.0))
        .unwrap();
    assert!(payroll.get("issuer").is_none());
}

/// PRINCIPLES: recorded history is appended, never rewritten.
#[test]
fn observed_net_worth_is_kept_past_two_years() {
    let start = NaiveDate::from_ymd_opt(2023, 1, 1).unwrap();
    let mut previous: Snapshot =
        serde_json::from_str(include_str!("../../../../src/data/empty.json")).unwrap();
    previous.observed_net_worth_history = (0..1_000)
        .map(|day| point(&(start + chrono::Duration::days(day)).to_string(), 100.0))
        .collect();
    let today = start + chrono::Duration::days(1_000);
    let kept = observed_history(&previous, Decimal::from(200), today, true);
    assert_eq!(kept.len(), 1_001);
    assert_eq!(kept[0].date, "2023-01-01");
    assert_eq!(kept.last().unwrap().value, 200.0);
}
