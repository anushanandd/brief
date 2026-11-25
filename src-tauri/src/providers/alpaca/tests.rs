use super::*;
use crate::providers::market_stream::{publish_market_backfill, ChartFrames};

#[tokio::test]
async fn empty_market_requests_match_frontend_shape_without_credentials() {
    let providers = Providers::new().unwrap();
    let response = providers
        .market_snapshots(vec!["bad,symbol".into()])
        .await
        .unwrap();
    let value = serde_json::to_value(response).unwrap();
    assert_eq!(value["snapshots"], json!({}));
    assert_eq!(value["session"], "Market closed");
    assert_eq!(value["pollIntervalMs"], Value::Null);
    assert_eq!(
        normalize_stock_symbols(vec![
            " aapl ".into(),
            "AAPL".into(),
            "BRK.B".into(),
            "bad,symbol".into()
        ]),
        vec!["AAPL", "BRK.B"],
    );
}

#[test]
fn parses_available_alpaca_daily_closes() {
    assert_eq!(
        parse_alpaca_history(&json!([
            { "t": "2026-08-28T04:00:00Z", "c": 211.82 },
            { "t": "2026-08-29T04:00:00Z", "c": null }
        ])),
        vec![json!({ "date": "2026-08-28", "value": 211.82 })]
    );
}

#[test]
fn weekly_reference_is_seven_calendar_days_earlier() {
    let now = DateTime::parse_from_rfc3339("2026-09-15T18:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(
        weekly_reference_window(now),
        (
            "2026-09-08".into(),
            "2026-09-01".into(),
            "2026-09-09".into()
        )
    );
}

#[test]
fn weekly_reference_uses_the_new_york_day() {
    // 7:30 p.m. Tuesday in New York is already Wednesday in UTC.
    let now = DateTime::parse_from_rfc3339("2026-12-09T00:30:00Z")
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(weekly_reference_window(now).0, "2026-12-01");
}

#[test]
fn previous_close_is_the_last_session_before_the_price() {
    let snapshot = |trade: &str, daily: &str, previous: &str| {
        parse_market_snapshots(
            &json!({ "SPY": {
                "latestTrade": { "p": 103.0, "t": trade },
                "dailyBar": { "c": 102.0, "t": daily },
                "prevDailyBar": { "c": 100.0, "t": previous }
            }}),
            "iex",
        )
        .remove("SPY")
        .unwrap()
    };
    let (monday, friday) = ("2026-10-05T04:00:00Z", "2026-10-02T04:00:00Z");
    // Tuesday's pre-market: Monday's bar is the last session, not the one before it.
    let early = snapshot("2026-10-06T12:00:00Z", monday, friday);
    assert_eq!(early.previous_close, 102.0);
    assert_eq!(
        early.previous_close_as_of.as_deref(),
        Some("2026-10-05T20:00:00+00:00")
    );
    // During Monday's session, Monday's bar is today's.
    let open = snapshot("2026-10-05T18:00:00Z", monday, friday);
    assert_eq!(open.previous_close, 100.0);
    assert_eq!(
        open.previous_close_as_of.as_deref(),
        Some("2026-10-02T20:00:00+00:00")
    );
    // A session that closed at 1 p.m. is stamped then.
    let short = snapshot(
        "2026-11-30T15:00:00Z",
        "2026-11-30T05:00:00Z",
        "2026-11-27T05:00:00Z",
    );
    assert_eq!(
        short.previous_close_as_of.as_deref(),
        Some("2026-11-27T18:00:00+00:00")
    );
}

#[test]
fn weekly_references_use_the_latest_bar_on_or_before_the_target() {
    assert_eq!(
        parse_weekly_reference_closes(
            &json!({
                "bars": {
                    "AAPL": [
                        { "t": "2026-09-04T04:00:00Z", "c": 230.0 },
                        { "t": "2026-09-02T04:00:00Z", "c": 220.0 },
                        { "t": "2026-09-03T04:00:00Z", "c": 225.0 }
                    ],
                    "TEST": [{ "t": "2026-09-01T04:00:00Z", "c": 25.0 }]
                }
            }),
            "2026-09-03"
        ),
        BTreeMap::from([
            (
                "AAPL".into(),
                WeeklyReference {
                    price: 225.0,
                    date: "2026-09-03".into()
                }
            ),
            (
                "TEST".into(),
                WeeklyReference {
                    price: 25.0,
                    date: "2026-09-01".into()
                }
            )
        ])
    );
}

#[test]
fn parses_alpaca_market_data_and_rejects_unsafe_symbols() {
    let snapshots = parse_market_snapshots(
        &json!({
            "snapshots": { "AAPL": {
                "latestTrade": { "p": 230.0, "t": "2026-09-01T17:00:00Z" },
                "prevDailyBar": { "c": 225.0, "t": "2026-08-31T04:00:00Z" }
            }}
        }),
        "iex",
    );
    let snapshot = snapshots.get("AAPL").unwrap();
    assert_eq!(snapshot.price, 230.0);
    assert_eq!(
        snapshot.previous_close_as_of.as_deref(),
        Some("2026-08-31T20:00:00+00:00")
    );
    assert!((snapshot.daily_change_pct - 2.222222).abs() < 0.000001);

    assert!(stock_symbol("AAPL,MSFT").is_err());
}

#[test]
fn selects_alpaca_feeds_from_the_authoritative_market_clock_and_parses_quotes() {
    let schedule = |nasdaq_phase: &str, boats_phase: &str| {
        parse_alpaca_market_schedule(
            &json!({ "clocks": [
                {
                    "market": { "acronym": "NASDAQ" },
                    "phase": nasdaq_phase,
                    "phase_until": "2026-09-08T20:00:00Z"
                },
                {
                    "market": { "acronym": "BOATS" },
                    "phase": boats_phase,
                    "phase_until": "2026-09-08T08:00:00Z"
                }
            ]}),
            "2026-09-08T01:00:00Z".parse().unwrap(),
        )
        .unwrap()
        .session
    };
    assert_eq!(schedule("pre", "closed"), AlpacaMarketSession::PreMarket);
    assert_eq!(schedule("core", "closed"), AlpacaMarketSession::Core);
    assert_eq!(schedule("post", "closed"), AlpacaMarketSession::AfterHours);
    assert_eq!(schedule("closed", "core"), AlpacaMarketSession::Overnight);
    assert_eq!(schedule("closed", "closed"), AlpacaMarketSession::Closed);

    let holiday = parse_alpaca_market_schedule(
        &json!({ "clocks": [{
            "market": { "acronym": "NASDAQ" },
            "phase": "closed",
            "phase_until": "2026-09-08T08:00:00-04:00"
        }]}),
        "2026-09-07T14:00:00Z".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(holiday.session, AlpacaMarketSession::Closed);
    assert_eq!(
        holiday.next_transition_at.to_rfc3339(),
        "2026-09-08T12:00:00+00:00"
    );

    assert_eq!(
        quote_midpoint(&json!({ "bp": 229.0, "ap": 231.0 })),
        Some(230.0)
    );

    let snapshots = parse_market_snapshots(
        &json!({ "snapshots": { "AAPL": {
            "latestTrade": { "p": 225.0, "t": "2026-09-02T23:45:00Z" },
            "latestQuote": { "bp": 229.0, "ap": 231.0, "t": "2026-09-03T00:00:00Z" },
            "prevDailyBar": { "c": 224.0 }
        }}}),
        "overnight",
    );
    assert_eq!(snapshots["AAPL"].price, 230.0);
    assert_eq!(snapshots["AAPL"].as_of, "2026-09-03T00:00:00Z");

    // No previous day's bar: the day's move is unknown, not flat.
    let unknown = parse_market_snapshots(
        &json!({ "AAPL": { "latestTrade": { "p": 225.0, "t": "2026-09-02T23:45:00Z" } } }),
        "iex",
    );
    assert_eq!(unknown["AAPL"].day_change_pct(), None);
}

#[test]
fn groups_minute_bars_and_preserves_price_references() {
    let seed = BTreeMap::from([(
        "AAPL".into(),
        MarketSnapshot {
            symbol: "AAPL".into(),
            price: 230.0,
            previous_close: 225.0,
            previous_close_as_of: Some("2026-09-05T20:00:00Z".into()),
            daily_change_pct: 0.0,
            weekly_change_pct: Some(4.5),
            weekly_reference_price: Some(220.0),
            weekly_reference_date: Some("2026-09-01".into()),
            as_of: "2026-09-08T01:02:00Z".into(),
        },
    )]);
    let frames = parse_market_bar_frames(
        &json!({ "bars": { "AAPL": [
            { "t": "2026-09-08T01:00:00Z", "c": 228.0 },
            { "t": "2026-09-08T01:01:00Z", "c": 229.0 }
        ]}}),
        &seed,
    );

    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].snapshots["AAPL"].price, 228.0);
    assert_eq!(frames[0].snapshots["AAPL"].previous_close, 225.0);
    assert_eq!(frames[1].as_of, "2026-09-08T01:01:00Z");

    let market = MarketSnapshots {
        snapshots: seed.clone(),
        session: "Market closed".into(),
        feed: "iex".into(),
        delay_minutes: 0,
        as_of: Some("2026-09-08T01:02:00Z".into()),
        next_transition_at: Some("2026-09-08T08:00:00Z".into()),
        poll_interval_ms: None,
        history_feed: "iex".into(),
        history_delay_minutes: 0,
    };
    let mut chart = ChartFrames::new(seed);
    let mut published = Vec::new();
    let mut publish = |tick: MarketStreamTick| {
        published.push(
            tick.backfill
                .into_iter()
                .map(|frame| frame.as_of)
                .collect::<Vec<_>>(),
        );
        Ok(())
    };
    publish_market_backfill(&market, frames.clone(), &mut chart, &mut publish).unwrap();
    publish_market_backfill(&market, frames, &mut chart, &mut publish).unwrap();
    // The run goes as one message, so its changes are read once; frames already sent aren't.
    assert_eq!(
        published,
        [["2026-09-08T01:00:00Z", "2026-09-08T01:01:00Z"]]
    );
    assert_eq!(AlpacaMarketSession::Overnight.history_feed(), "boats");
    assert_eq!(AlpacaMarketSession::Overnight.history_delay_minutes(), 15);
}

#[tokio::test]
async fn closes_for_many_symbols_take_a_few_requests() {
    let (base, asked) = crate::providers::tests::serve_locally(|path, _| match path {
        "/v2/stocks/bars" => (
            200,
            json!({
                "bars": { "TEST00": [{ "t": "2026-09-01T04:00:00Z", "c": 100.0 }] },
                "next_page_token": null
            }),
        ),
        _ => (200, json!({ "bars": [] })),
    });
    let mut providers = Providers::new().unwrap();
    providers.alpaca_base = base;
    let symbols: Vec<String> = (0..12).map(|index| format!("TEST{index:02}")).collect();
    let credentials = AlpacaCredentials {
        key_id: "test".into(),
        secret_key: "test".into(),
    };
    let histories = providers
        .sync_security_history_from_alpaca(&credentials, &symbols, "split")
        .await
        .unwrap();
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(histories.len(), 12);
    assert_eq!(
        histories["TEST00"],
        [json!({ "date": "2026-09-01", "value": 100.0 })]
    );
    // A symbol Alpaca has no closes for maps to none.
    assert!(histories["TEST11"].is_empty());
}

#[tokio::test]
async fn one_bad_symbol_costs_only_its_own_closes() {
    // As Alpaca documents: one invalid symbol rejects the whole request with a 400.
    let (base, asked) = crate::providers::tests::serve_queries(|_, query, _| {
        let symbols = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("symbols="))
            .unwrap_or_default()
            .replace("%2C", ",");
        if symbols.split(',').any(|symbol| symbol == "BAD") {
            return (400, json!({ "message": "invalid symbol: BAD" }));
        }
        let bars: serde_json::Map<String, Value> = symbols
            .split(',')
            .map(|symbol| {
                (
                    symbol.to_owned(),
                    json!([{ "t": "2026-09-01T04:00:00Z", "c": 100.0 }]),
                )
            })
            .collect();
        (200, json!({ "bars": bars, "next_page_token": null }))
    });
    let mut providers = Providers::new().unwrap();
    providers.alpaca_base = base;
    let mut symbols: Vec<String> = (0..4).map(|index| format!("TEST{index:02}")).collect();
    symbols.push("BAD".into());
    let credentials = AlpacaCredentials {
        key_id: "test".into(),
        secret_key: "test".into(),
    };
    let histories = providers
        .sync_security_history_from_alpaca(&credentials, &symbols, "split")
        .await
        .unwrap();
    // The rejected group is asked again one symbol at a time.
    assert_eq!(asked.lock().unwrap().len(), 1 + symbols.len());
    assert_eq!(histories.len(), 4);
    assert!(!histories.contains_key("BAD"));
    assert_eq!(histories["TEST03"].len(), 1);
}

#[tokio::test]
async fn one_bad_symbol_costs_only_its_own_quote() {
    let (base, asked) = crate::providers::tests::serve_queries(|path, query, _| {
        assert_eq!(path, "/v2/stocks/snapshots");
        let symbols = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("symbols="))
            .unwrap_or_default()
            .replace("%2C", ",");
        if symbols.split(',').any(|symbol| symbol == "BAD") {
            return (400, json!({ "message": "invalid symbol: BAD" }));
        }
        let snapshots: serde_json::Map<String, Value> = symbols
            .split(',')
            .map(|symbol| {
                (
                    symbol.to_owned(),
                    json!({ "latestTrade": { "p": 100.0, "t": "2026-09-01T15:00:00Z" } }),
                )
            })
            .collect();
        (200, Value::Object(snapshots))
    });
    let mut providers = Providers::new().unwrap();
    providers.alpaca_base = base;
    let mut symbols: Vec<String> = (0..4).map(|index| format!("TEST{index:02}")).collect();
    symbols.push("BAD".into());
    let credentials = AlpacaCredentials {
        key_id: "test".into(),
        secret_key: "test".into(),
    };
    let snapshots = providers
        .snapshots_for(&credentials, &symbols, "iex")
        .await
        .unwrap();
    assert_eq!(asked.lock().unwrap().len(), 1 + symbols.len());
    assert_eq!(snapshots.len(), 4);
    assert_eq!(snapshots["TEST03"].price, 100.0);
    assert!(!snapshots.contains_key("BAD"));
}

#[tokio::test]
async fn a_rejected_first_symbol_does_not_end_live_quotes() {
    // BAD comes first alphabetically, so the feed check asks about it first.
    let (base, asked) = crate::providers::tests::serve_queries(|path, query, _| {
        let symbols = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("symbols="))
            .unwrap_or_default()
            .replace("%2C", ",");
        match path {
            "/v2/stocks/BAD/bars" => (400, json!({ "message": "invalid symbol: BAD" })),
            "/v2/stocks/snapshots" if symbols.split(',').any(|symbol| symbol == "BAD") => {
                (400, json!({ "message": "invalid symbol: BAD" }))
            }
            "/v2/stocks/snapshots" => (
                200,
                json!({ symbols: { "latestTrade": { "p": 100.0, "t": "2026-09-01T15:00:00Z" } } }),
            ),
            _ => (200, json!({ "bars": {}, "next_page_token": null })),
        }
    });
    let mut providers = Providers::new().unwrap();
    providers.alpaca_base = base;
    *providers.alpaca_cache.lock().unwrap() = Some((
        0,
        AlpacaCredentials {
            key_id: "test".into(),
            secret_key: "test".into(),
        },
    ));
    *providers.market_schedule.lock().unwrap() = Some(AlpacaMarketSchedule {
        session: AlpacaMarketSession::Closed,
        next_transition_at: Utc::now() + Duration::hours(6),
    });
    let quotes = providers
        .market_snapshots(vec!["BAD".into(), "TEST00".into()])
        .await
        .unwrap();
    assert_eq!(quotes.snapshots["TEST00"].price, 100.0);
    assert!(!quotes.snapshots.contains_key("BAD"));
    // The feed check went on to the next symbol.
    assert!(asked
        .lock()
        .unwrap()
        .iter()
        .any(|path| path == "/v2/stocks/TEST00/bars"));
}

#[test]
fn history_covers_every_symbol_a_brokerage_held_or_traded() {
    let plaid = PlaidData {
        investment_accounts: vec![json!({ "account_id": "plan", "subtype": "stock plan" })],
        holdings: vec![
            json!({ "account_id": "plan", "security_id": "granted" }),
            json!({ "account_id": "other", "security_id": "elsewhere" }),
        ],
        securities: vec![
            json!({ "security_id": "granted", "ticker_symbol": "PLAN" }),
            json!({ "security_id": "elsewhere", "ticker_symbol": "SKIP" }),
        ],
        ..PlaidData::default()
    };
    let snaptrade = SnapTradeData {
        positions: BTreeMap::from([(
            "brokerage".into(),
            vec![json!({ "instrument": { "symbol": "held" } })],
        )]),
        activities: BTreeMap::from([(
            "brokerage".into(),
            vec![
                json!({ "type": "SELL", "units": "-2", "symbol": { "raw_symbol": "SOLD" } }),
                json!({ "type": "DIVIDEND", "units": 0, "symbol": { "symbol": "CASH" } }),
                json!({ "type": "BUY", "units": 1, "symbol": { "symbol": "bad,symbol" } }),
            ],
        )]),
        ..SnapTradeData::default()
    };
    assert_eq!(
        security_history_symbols(&plaid, Some(&snaptrade)),
        ["HELD", "PLAN", "SOLD"]
    );
}
