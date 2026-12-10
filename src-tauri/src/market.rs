//! The app's one live market service. While the window is visible and Alpaca is configured, it
//! streams the held symbols, reprices positions, and sends `MarketProjection` updates with the
//! account totals at live values and each chart's change. Live prices overlay the committed
//! snapshot and never rewrite it: the renderer applies an update only when its `revision` and
//! `updatedAt` match the snapshot it holds (`compatibleMarketProjection`).
//!
//! The startup frame and each stream's first frame draw from the same cached bars, so a
//! restarted stream keeps its detail. The fresh week and month arrive as a separate message;
//! until then the renderer keeps the saved frame's changes rather than show one read from a
//! partial line. Each stream start's day of minute bars arrives as one `backfill` message;
//! live bars after it come one a minute, so a correction repairs its own minute. The Holdings
//! chart has its own pipeline and never replaces these subscriptions.

mod intraday;

use std::{collections::BTreeMap, time::Duration as StdDuration};

use chrono::{DateTime, Utc};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{
    finance_contract::{MarketProjection, Snapshot},
    financial_engine, providers, session, AppState,
};

const DEFAULT_MARKET_UPDATE_INTERVAL_MS: u64 = 10_000;

pub(super) fn market_update_interval(milliseconds: Option<u64>) -> StdDuration {
    StdDuration::from_millis(
        milliseconds
            .unwrap_or(DEFAULT_MARKET_UPDATE_INTERVAL_MS)
            .clamp(1_000, 60_000),
    )
}

#[tauri::command(async)]
pub(crate) fn get_saved_market(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<Value>, String> {
    let storage = state.storage()?;
    if storage.ensure_writable().is_err() {
        return Ok(None);
    }
    let Some(market) = state.startup_market.load(&storage.data.snapshot) else {
        return Ok(None);
    };
    let snapshot = &storage.data.snapshot;
    let settings = &storage.data.settings;
    let market = live_market(
        &market,
        snapshot,
        &storage.data.provider_data.corporate_actions,
    );
    let bars = saved_bars(&app, snapshot);
    // Without the view there are no recorded closes to land on; the frame stays as it is.
    let view = bars.as_ref().and_then(|_| storage.read_view().ok());
    let mut response = frame(
        snapshot,
        settings,
        &market,
        view.as_deref().zip(bars.as_ref()),
        chrono::Local::now().date_naive(),
        Utc::now(),
    )?;
    response["cached"] = true.into();
    Ok(Some(response))
}

/// The bars saved on disk for every holding: the week's, or `None` when any is missing, and
/// the month's when every holding has them.
fn saved_bars(app: &AppHandle, snapshot: &Snapshot) -> Option<intraday::Bars> {
    let cache = price_cache(app)?;
    let symbols = quoted_symbols(snapshot);
    let saved = |range| providers::holding_market::cached_histories(&cache, &symbols, range);
    Some(intraday::Bars {
        week: saved(intraday::WEEK_SECONDS)?,
        month: saved(intraday::MONTH_SECONDS),
    })
}

/// A first frame, at launch or when a stream starts: the quotes and the committed snapshot
/// repriced at them, with each line drawn from the saved bars when there are some, so the
/// chart keeps its detail until fresh bars arrive instead of falling back to two points.
fn frame(
    snapshot: &Snapshot,
    settings: &crate::settings::FinanceSettings,
    market: &providers::MarketSnapshots,
    saved: Option<(&crate::insights::View, &intraday::Bars)>,
    today: chrono::NaiveDate,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    let mut response = market_payload(snapshot, settings, market, today)?;
    if let Some((view, bars)) = saved {
        with_bars(
            &mut response,
            snapshot,
            settings,
            view,
            market,
            bars,
            today,
            now,
        )?;
    }
    Ok(response)
}

/// Where verified security history is saved.
fn price_cache(app: &AppHandle) -> Option<std::path::PathBuf> {
    Some(
        app.path()
            .app_data_dir()
            .ok()?
            .join("market-prices.sqlite3"),
    )
}

/// The holdings live quotes price.
fn quoted_symbols(snapshot: &Snapshot) -> Vec<String> {
    let symbols: std::collections::BTreeSet<String> = snapshot
        .holdings
        .iter()
        .filter(|holding| holding.quote_eligible == Some(true))
        .map(|holding| holding.ticker.trim().to_ascii_uppercase())
        .collect();
    symbols.into_iter().collect()
}

/// The recorded history of the accounts' line: net worth less the spending cards, as Home and
/// All accounts draw it, or net worth itself when no card is set apart.
fn accounts_history(view: &crate::insights::View) -> &[crate::finance_contract::Point] {
    view.insights
        .as_ref()
        .and_then(|insights| insights.accounts_total.as_ref())
        .map_or(&view.snapshot.net_worth_history, |total| &total.history)
}

/// Each account group's saved value and history.
fn group_history(view: &crate::insights::View) -> &[crate::insights::totals::GroupHistory] {
    view.insights
        .as_ref()
        .map_or(&[], |insights| &insights.group_history)
}

/// The intraday week and month in place of the frame's two points on every line that includes
/// the holdings (each brokerage, their total, net worth, the accounts, and each account group
/// holding securities), when every holding's week of bars is at hand; otherwise the frame
/// stays as it is. `snapshot` is the committed one the stream values; `view` supplies each
/// line's recorded closes.
#[allow(clippy::too_many_arguments)]
fn with_bars(
    response: &mut Value,
    snapshot: &Snapshot,
    settings: &crate::settings::FinanceSettings,
    view: &crate::insights::View,
    market: &providers::MarketSnapshots,
    bars: &intraday::Bars,
    today: chrono::NaiveDate,
    now: DateTime<Utc>,
) -> Result<(), String> {
    let lines = intraday::intraday_series(
        snapshot,
        settings,
        &market.snapshots,
        bars,
        &intraday::recorded_closes(&view.snapshot, accounts_history(view), group_history(view)),
        today,
        now,
    )?;
    if lines.is_empty() {
        return Ok(());
    }
    let current = serde_json::from_value(response["chartSeries"].take()).unwrap_or_default();
    response["chartSeries"] = json(intraday::with_intraday(current, lines))?;
    Ok(())
}

fn json(value: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// Quotes with the committed snapshot repriced at them and the chart points they make.
fn market_payload(
    snapshot: &Snapshot,
    settings: &crate::settings::FinanceSettings,
    market: &providers::MarketSnapshots,
    today: chrono::NaiveDate,
) -> Result<Value, String> {
    let mut response = json(market)?;
    response["projection"] = projection_json(
        &project(snapshot, settings, &market.snapshots, false, today)?,
        settings,
    )?;
    response["chartSeries"] = json(market_chart_series(snapshot, settings, market, today)?)?;
    Ok(response)
}

/// How long after a split a holding's saved shares may still be the old count.
const SPLIT_LAG_DAYS: i64 = 10;

/// The quotes as the portfolio may use them, given the saved splits. A quote already split while
/// the saved shares are not yet is left out, so the holding keeps its committed value until a
/// refresh brings the new shares; on a split's first session the previous close, which Alpaca
/// doesn't adjust, is restated in new shares.
fn live_quotes(
    quotes: &BTreeMap<String, providers::MarketSnapshot>,
    feed: &str,
    snapshot: &Snapshot,
    actions: &[providers::CorporateAction],
) -> BTreeMap<String, providers::MarketSnapshot> {
    let overnight = matches!(feed, "overnight" | "boats");
    let mut live = quotes.clone();
    live.retain(|symbol, quote| {
        let Some(day) =
            session::instant(&quote.as_of).map(|at| session::Session::trading(at, overnight).date)
        else {
            return true;
        };
        for action in actions {
            let providers::CorporateAction::Split {
                symbol: split,
                ex_date,
                old_rate,
                new_rate,
            } = action
            else {
                continue;
            };
            if split != symbol || *ex_date > day || *old_rate <= 0.0 || *new_rate <= 0.0 {
                continue;
            }
            let ratio = old_rate / new_rate;
            let stale = (day - *ex_date).num_days() < SPLIT_LAG_DAYS
                && snapshot.holdings.iter().any(|holding| {
                    holding.ticker.trim().eq_ignore_ascii_case(symbol)
                        && holding.price.is_some_and(|saved| {
                            (quote.price - saved * ratio).abs() < (quote.price - saved).abs()
                        })
                });
            if stale {
                return false;
            }
            if *ex_date == day {
                quote.previous_close *= ratio;
                quote.daily_change_pct = (quote.price / quote.previous_close - 1.0) * 100.0;
            }
        }
        true
    });
    live
}

/// `market` with its quotes as the portfolio may use them (`live_quotes`); the summary reads its
/// quotes through this too.
pub(crate) fn live_market(
    market: &providers::MarketSnapshots,
    snapshot: &Snapshot,
    actions: &[providers::CorporateAction],
) -> providers::MarketSnapshots {
    providers::MarketSnapshots {
        snapshots: live_quotes(&market.snapshots, &market.feed, snapshot, actions),
        ..market.clone()
    }
}

/// The committed valuation at these quotes, with the user's closed and manual accounts
/// applied as the view applies them, so live totals agree with saved ones. Manual accounts
/// take their value on `today`.
fn project(
    snapshot: &Snapshot,
    settings: &crate::settings::FinanceSettings,
    quotes: &BTreeMap<String, providers::MarketSnapshot>,
    historical: bool,
    today: chrono::NaiveDate,
) -> Result<MarketProjection, String> {
    let mut projection = if historical {
        financial_engine::apply_historical_market_snapshots(snapshot, quotes)?
    } else {
        financial_engine::apply_market_snapshots(snapshot, quotes)?
    };
    financial_engine::manual::adjust_projection(&mut projection, snapshot, settings, today);
    Ok(projection)
}

/// The live chart lines as the renderer holds them: the first frame's, then the lines drawn
/// from bars with any points that followed them, then each update's point, one a minute.
#[derive(Default)]
struct LiveLines(BTreeMap<String, Vec<(i64, f64)>>);

impl LiveLines {
    fn parse(series: &Value) -> BTreeMap<String, Vec<(i64, f64)>> {
        series
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, points)| {
                let points = points
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|point| Some((point["time"].as_i64()?, point["value"].as_f64()?)))
                    .collect();
                (id.clone(), points)
            })
            .collect()
    }

    /// The first frame's lines.
    fn replace(&mut self, series: &Value) {
        self.0 = Self::parse(series);
    }

    /// The week of bars, then the points that came after it.
    fn with_history(&mut self, series: &Value) {
        for (id, mut week) in Self::parse(series) {
            let last = week.last().map_or(i64::MIN, |(time, _)| *time);
            let later = self
                .0
                .get(&id)
                .into_iter()
                .flatten()
                .filter(|(time, _)| *time > last)
                .copied()
                .collect::<Vec<_>>();
            week.extend(later);
            self.0.insert(id, week);
        }
    }

    /// An update's point on each line, replacing the one in the same minute.
    fn upsert(&mut self, points: &BTreeMap<String, Value>) {
        for (id, point) in points {
            let (Some(time), Some(value)) = (point["time"].as_i64(), point["value"].as_f64())
            else {
                continue;
            };
            let time = time.div_euclid(60) * 60;
            let line = self.0.entry(id.clone()).or_default();
            match line
                .iter_mut()
                .find(|(at, _)| at.div_euclid(60) * 60 == time)
            {
                Some(existing) => *existing = (time, value),
                None => {
                    line.push((time, value));
                    line.sort_by_key(|(at, _)| *at);
                }
            }
        }
    }

    /// A run of points on each line at once, each replacing the one in its minute.
    fn merge(&mut self, points: &BTreeMap<String, Vec<Value>>) {
        for (id, incoming) in points {
            let line = self.0.entry(id.clone()).or_default();
            let mut by_minute: BTreeMap<i64, (i64, f64)> = line
                .iter()
                .map(|point| (point.0.div_euclid(60) * 60, *point))
                .collect();
            for point in incoming {
                if let (Some(time), Some(value)) = (point["time"].as_i64(), point["value"].as_f64())
                {
                    let minute = time.div_euclid(60) * 60;
                    by_minute.insert(minute, (minute, value));
                }
            }
            *line = by_minute.into_values().collect();
        }
    }

    /// Each value chart's change over each window ending `now`, at these lines. Net worth
    /// draws the accounts' line, which leaves out the spending cards.
    fn changes(
        &self,
        view: &crate::insights::View,
        settings: &crate::settings::FinanceSettings,
        net_worth: f64,
        now: i64,
    ) -> Vec<crate::insights::chart_change::ChartChanges> {
        use crate::insights::chart_change;
        let history = accounts_history(view);
        let mut lines = self.0.clone();
        if let Some(accounts) = lines.get("accounts").cloned() {
            lines.insert(chart_change::NET_WORTH.into(), accounts);
        }
        chart_change::changes(
            &chart_change::series(
                &view.snapshot,
                settings,
                history,
                net_worth,
                group_history(view),
            ),
            &lines,
            now,
        )
    }
}

/// The projection as the renderer reads it, with its account totals from the live values.
fn projection_json(
    projection: &MarketProjection,
    settings: &crate::settings::FinanceSettings,
) -> Result<Value, String> {
    let mut value = json(projection)?;
    value["rollup"] = json(crate::insights::rollup::rollup(
        &projection.accounts,
        &projection.holdings,
        projection.net_worth,
        settings,
    ))?;
    Ok(value)
}

/// Each chart's point at `time`: net worth, the accounts' total without the spending cards,
/// each brokerage, and each account group holding live-priced securities, its other accounts
/// at their known values. A group with an unknown value has no point.
fn market_chart_values(
    projection: &MarketProjection,
    settings: &crate::settings::FinanceSettings,
    time: i64,
) -> BTreeMap<String, Value> {
    let point = |value: f64| serde_json::json!({ "time": time, "value": value });
    let mut values = BTreeMap::new();
    if !projection.net_worth_incomplete && projection.net_worth.is_finite() {
        values.insert("net-worth".into(), point(projection.net_worth));
        values.insert(
            "accounts".into(),
            point(crate::insights::rollup::without_cards(
                &projection.accounts,
                projection.net_worth,
                settings,
            )),
        );
    }
    let investments_incomplete = projection.accounts.iter().any(|account| {
        matches!(account.r#type.as_str(), "brokerage" | "retirement") && account.value.is_none()
    });
    for account in &projection.brokerage_performance {
        if (account.account_id == "total" && investments_incomplete)
            || !account.current_value.is_finite()
        {
            continue;
        }
        values.insert(account.account_id.clone(), point(account.current_value));
    }
    let quoted = projection
        .holdings
        .iter()
        .filter(|holding| holding.quote_eligible == Some(true))
        .map(|holding| holding.account_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let market_types = projection
        .accounts
        .iter()
        .filter(|account| quoted.contains(account.id.as_str()))
        .map(|account| account.r#type.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for group in crate::insights::rollup::listed(&projection.accounts, settings) {
        if let Some(value) = group.value.filter(|value| value.is_finite()) {
            if market_types.contains(group.account_type.as_str()) {
                values.insert(
                    crate::insights::totals::group_series_id(&group.account_type),
                    point(value),
                );
            }
        }
    }
    values
}

/// Each line's points at a backfill's minutes, oldest first: the committed snapshot valued at
/// each minute's prices.
fn backfill_points(
    snapshot: &Snapshot,
    settings: &crate::settings::FinanceSettings,
    frames: &[providers::MarketFrame],
    feed: &str,
    actions: &[providers::CorporateAction],
    today: chrono::NaiveDate,
) -> Result<BTreeMap<String, Vec<Value>>, String> {
    let mut points = BTreeMap::<String, Vec<Value>>::new();
    for frame in frames {
        let Ok(time) = DateTime::parse_from_rfc3339(&frame.as_of) else {
            continue;
        };
        let quotes = live_quotes(&frame.snapshots, feed, snapshot, actions);
        let projection = project(snapshot, settings, &quotes, true, today)?;
        for (id, point) in market_chart_values(&projection, settings, time.timestamp()) {
            points.entry(id).or_default().push(point);
        }
    }
    Ok(points)
}

fn market_chart_series(
    snapshot: &Snapshot,
    settings: &crate::settings::FinanceSettings,
    market: &providers::MarketSnapshots,
    today: chrono::NaiveDate,
) -> Result<BTreeMap<String, Vec<Value>>, String> {
    let close_time = market
        .snapshots
        .values()
        .filter_map(|snapshot| snapshot.previous_close_as_of.as_deref())
        .filter_map(|value| DateTime::parse_from_rfc3339(value).ok())
        .max();
    let mut series = BTreeMap::<String, Vec<Value>>::new();

    if let Some(as_of) = close_time {
        let closes = market
            .snapshots
            .iter()
            .map(|(symbol, current)| {
                let mut previous = current.clone();
                previous.price = current.previous_close;
                previous.daily_change_pct = 0.0;
                previous.weekly_change_pct = current
                    .weekly_reference_price
                    .map(|reference| (previous.price - reference) / reference * 100.0);
                previous.as_of = as_of.to_rfc3339();
                (symbol.clone(), previous)
            })
            .collect::<BTreeMap<_, _>>();
        let projection = project(snapshot, settings, &closes, true, today)?;
        for (id, point) in market_chart_values(&projection, settings, as_of.timestamp()) {
            series.entry(id).or_default().push(point);
        }
    }

    if let Some(as_of) = market
        .as_of
        .as_deref()
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .filter(|as_of| close_time.is_none_or(|close| *as_of > close))
    {
        let projection = project(snapshot, settings, &market.snapshots, false, today)?;
        for (id, point) in market_chart_values(&projection, settings, as_of.timestamp()) {
            series.entry(id).or_default().push(point);
        }
    }
    Ok(series)
}

pub(super) fn cancel_stream(
    stream: &mut Option<(String, tokio::sync::watch::Sender<bool>)>,
    request_id: Option<&str>,
) {
    if request_id.is_none_or(|id| stream.as_ref().is_some_and(|(active, _)| active == id)) {
        if let Some((_, cancel)) = stream.take() {
            let _ = cancel.send(true);
        }
    }
}

#[tauri::command]
pub(crate) async fn start_market_stream(
    symbols: Vec<String>,
    update_interval_ms: Option<u64>,
    request_id: String,
    updates: tauri::ipc::Channel<Value>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if request_id.is_empty() || request_id.len() > 100 {
        return Err("Invalid market request".into());
    }
    let symbols = providers::normalize_stock_symbols(symbols);
    let (cancel, mut receiver) = tokio::sync::watch::channel(false);
    {
        let mut stream = state
            .market_owner
            .lock()
            .map_err(|_| "Market stream state unavailable")?;
        cancel_stream(&mut stream, None);
        *stream = Some((request_id, cancel));
        state.providers.market_streams.start(symbols.clone());
    }
    let market = tokio::select! {
        _ = receiver.changed() => return Ok(()),
        result = state.providers.market_snapshots(symbols.clone()) => result?,
    };
    if *receiver.borrow() {
        return Ok(());
    }
    // The lines as the renderer will hold them, so each message can carry the changes they show.
    let lines = std::sync::Arc::new(std::sync::Mutex::new(LiveLines::default()));
    let response = {
        let storage = state.storage()?;
        state.startup_market.save(&storage.data.snapshot, &market);
        let view = storage.read_view()?;
        // A restarted stream, after the window was hidden or the snapshot changed, starts from
        // the saved bars rather than redrawing the detail once fresh ones arrive.
        let bars = saved_bars(&app, &storage.data.snapshot);
        let mut response = frame(
            &storage.data.snapshot,
            &storage.data.settings,
            &live_market(
                &market,
                &storage.data.snapshot,
                &storage.data.provider_data.corporate_actions,
            ),
            bars.as_ref().map(|bars| (&*view, bars)),
            chrono::Local::now().date_naive(),
            Utc::now(),
        )?;
        let mut held = lines.lock().map_err(|_| "Market chart state unavailable")?;
        held.replace(&response["chartSeries"]);
        let net_worth = response["projection"]["rollup"]["netWorth"]
            .as_f64()
            .unwrap_or(view.snapshot.net_worth);
        response["chartChanges"] = json(held.changes(
            &view,
            &storage.data.settings,
            net_worth,
            Utc::now().timestamp(),
        ))?;
        response
    };
    updates
        .send(serde_json::json!({"kind": "update", "market": response}))
        .map_err(|error| error.to_string())?;
    if symbols.is_empty() {
        return Ok(());
    }

    // The week of five-minute bars and the month's half hours arrive a moment after the first
    // frame, as their own message, so they never roll the live prices back to the first
    // frame's. The renderer shows the changes once that message completes the lines, so one
    // always comes, without a week when there is none to add. The month is optional: without
    // it, the lines reach back a week.
    let no_week = serde_json::json!({ "kind": "history", "chartSeries": {} });
    if let Some(cache) = price_cache(&app) {
        let app = app.clone();
        let updates = updates.clone();
        let symbols = symbols.clone();
        let market = market.clone();
        let lines = lines.clone();
        let mut cancellation = receiver.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<AppState>();
            let providers = &state.providers;
            let bars = tokio::select! {
                _ = cancellation.changed() => return,
                bars = async {
                    let week = providers
                        .range_bars(&cache, &symbols, intraday::WEEK_SECONDS)
                        .await?;
                    let month = providers
                        .range_bars(&cache, &symbols, intraday::MONTH_SECONDS)
                        .await
                        .ok();
                    Ok::<_, String>(intraday::Bars { week, month })
                } => bars,
            };
            if *cancellation.borrow() {
                return;
            }
            let Ok(bars) = bars else {
                let _ = updates.send(no_week);
                return;
            };
            let message = (|| -> Result<Option<Value>, String> {
                let storage = state.storage()?;
                let view = storage.read_view()?;
                let mut payload = serde_json::json!({ "chartSeries": {} });
                with_bars(
                    &mut payload,
                    &storage.data.snapshot,
                    &storage.data.settings,
                    &view,
                    &live_market(
                        &market,
                        &storage.data.snapshot,
                        &storage.data.provider_data.corporate_actions,
                    ),
                    &bars,
                    chrono::Local::now().date_naive(),
                    Utc::now(),
                )?;
                let series = payload["chartSeries"].take();
                if series.as_object().is_none_or(|series| series.is_empty()) {
                    return Ok(None);
                }
                // The changes the lines show once the week joins them.
                let mut held = lines.lock().map_err(|_| "Market chart state unavailable")?;
                held.with_history(&series);
                let net_worth = view
                    .insights
                    .as_ref()
                    .map_or(view.snapshot.net_worth, |insights| {
                        insights.rollup.net_worth
                    });
                let changes = held.changes(
                    &view,
                    &storage.data.settings,
                    net_worth,
                    Utc::now().timestamp(),
                );
                Ok(Some(serde_json::json!({
                    "kind": "history",
                    "chartSeries": series,
                    "chartChanges": changes,
                })))
            })();
            let _ = updates.send(match message {
                Ok(Some(message)) => message,
                _ => no_week,
            });
        });
    } else {
        let _ = updates.send(no_week);
    }

    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let mut cancellation = receiver.clone();

        let stream = state.providers.stream_market_updates(
            symbols,
            market,
            market_update_interval(update_interval_ms),
            receiver.clone(),
            |tick| {
                if *receiver.borrow() {
                    return Ok(());
                }
                let storage = state.storage()?;
                let committed = &storage.data.snapshot;
                let settings = &storage.data.settings;
                let actions = &storage.data.provider_data.corporate_actions;
                let today = chrono::Local::now().date_naive();
                let market = live_market(&tick.market, committed, actions);
                let projection = project(committed, settings, &market.snapshots, false, today)?;
                if !tick.backfill.is_empty() {
                    // A stream start's minutes join the lines at once; live bars below stay one
                    // a minute, so a correction still repairs its own minute.
                    let points = backfill_points(
                        committed,
                        settings,
                        &tick.backfill,
                        &market.feed,
                        actions,
                        today,
                    )?;
                    let mut held = lines.lock().map_err(|_| "Market chart state unavailable")?;
                    held.merge(&points);
                    let now = points
                        .values()
                        .flatten()
                        .filter_map(|point| point["time"].as_i64())
                        .max()
                        .unwrap_or_else(|| Utc::now().timestamp());
                    let net_worth = crate::insights::rollup::without_cards(
                        &projection.accounts,
                        projection.net_worth,
                        settings,
                    );
                    let changes = held.changes(&*storage.read_view()?, settings, net_worth, now);
                    drop(held);
                    drop(storage);
                    return updates
                        .send(serde_json::json!({
                            "kind": "backfill",
                            "chartPoints": points,
                            "chartChanges": changes,
                        }))
                        .map_err(|error| error.to_string());
                }
                let chart_point = if let (Some(as_of), Some(chart_snapshots)) =
                    (tick.chart_as_of, tick.chart_snapshots)
                {
                    let chart_snapshots =
                        live_quotes(&chart_snapshots, &market.feed, committed, actions);
                    let chart_projection =
                        project(committed, settings, &chart_snapshots, true, today)?;
                    DateTime::parse_from_rfc3339(&as_of).ok().map(|time| {
                        market_chart_values(&chart_projection, settings, time.timestamp())
                    })
                } else {
                    tick.market
                        .as_of
                        .as_deref()
                        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
                        .map(|time| market_chart_values(&projection, settings, time.timestamp()))
                };
                state.startup_market.save(committed, &tick.market);
                // The point joins the lines, and the changes they show go with it.
                let chart_changes = match &chart_point {
                    Some(point) => {
                        let mut held =
                            lines.lock().map_err(|_| "Market chart state unavailable")?;
                        held.upsert(point);
                        if !tick.latest {
                            // A past minute of a run joins the lines; the run's last reads them.
                            None
                        } else {
                            let now = point
                                .values()
                                .filter_map(|point| point["time"].as_i64())
                                .max()
                                .unwrap_or_else(|| Utc::now().timestamp());
                            let net_worth = crate::insights::rollup::without_cards(
                                &projection.accounts,
                                projection.net_worth,
                                settings,
                            );
                            Some(json(held.changes(
                                &*storage.read_view()?,
                                settings,
                                net_worth,
                                now,
                            ))?)
                        }
                    }
                    None => None,
                };
                let projection = projection_json(&projection, settings)?;
                drop(storage);
                let mut payload = json(&market)?;
                payload["projection"] = projection;
                if let Some(point) = chart_point {
                    payload["chartPoint"] = json(point)?;
                }
                if let Some(changes) = chart_changes {
                    payload["chartChanges"] = changes;
                }
                updates
                    .send(serde_json::json!({"kind": "update", "market": payload}))
                    .map_err(|error| error.to_string())
            },
        );
        let result = tokio::select! {
            _ = cancellation.changed() => return,
            result = stream => result,
        };
        if let Err(error) = result {
            if !*receiver.borrow() {
                let _ = updates.send(serde_json::json!({"kind": "error", "message": error}));
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn stop_market_stream(
    request_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let mut owner = state
        .market_owner
        .lock()
        .map_err(|_| "Market state unavailable")?;
    if owner.as_ref().is_some_and(|(id, _)| id == &request_id) {
        cancel_stream(&mut owner, Some(&request_id));
        state.providers.market_streams.stop();
    }
    Ok(())
}

pub(super) fn reuse_holding_chart(
    owner: &mut Option<(String, tokio::sync::watch::Sender<bool>)>,
    chart: Option<&tokio::sync::watch::Sender<providers::holding_market::ChartSelection>>,
    selected: &providers::holding_market::ChartSelection,
) -> bool {
    let Some(chart) = chart.filter(|chart| !chart.is_closed()) else {
        return false;
    };
    let Some((id, cancel)) = owner.as_mut() else {
        return false;
    };
    if *id != chart.borrow().request_id || *cancel.borrow() {
        return false;
    }
    chart.send_replace(selected.clone());
    *id = selected.request_id.clone();
    true
}

#[tauri::command]
pub(crate) async fn start_holding_chart(
    symbol: String,
    range: u64,
    request_id: String,
    warm_symbols: Option<Vec<String>>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    providers::holding_market::resolution(range)?;
    let symbol = providers::normalize_stock_symbols(vec![symbol])
        .into_iter()
        .next()
        .ok_or("Invalid security symbol")?;
    if request_id.is_empty() || request_id.len() > 100 {
        return Err("Invalid chart request".into());
    }
    let cache = app
        .path()
        .app_data_dir()
        .map_err(|_| "Price cache directory unavailable")?
        .join("market-prices.sqlite3");
    let selected = providers::holding_market::ChartSelection {
        symbol,
        range,
        request_id: request_id.clone(),
        warm_symbols: warm_symbols
            .unwrap_or_default()
            .into_iter()
            .take(160)
            .filter(|s| !providers::normalize_stock_symbols(vec![s.clone()]).is_empty())
            .collect(),
    };
    let (cancel, receiver) = tokio::sync::watch::channel(false);
    let selection = {
        let mut owner = state
            .holding_owner
            .lock()
            .map_err(|_| "Market owner unavailable")?;
        let mut chart = state
            .holding_selection
            .lock()
            .map_err(|_| "Chart selection unavailable")?;
        if reuse_holding_chart(&mut owner, chart.as_ref(), &selected) {
            return Ok(());
        }
        cancel_stream(&mut owner, None);
        *owner = Some((request_id, cancel));
        let (sender, selection) = tokio::sync::watch::channel(selected);
        *chart = Some(sender);
        selection
    };
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let publish = |payload: Value| {
            if *receiver.borrow() {
                return;
            }
            let _ = app.emit("holding-chart-update", payload);
        };
        state
            .providers
            .run_holding_chart(selection, &cache, receiver.clone(), &publish)
            .await;
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn stop_holding_chart(
    request_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let mut chart = state
        .holding_owner
        .lock()
        .map_err(|_| "Security chart state unavailable")?;
    if chart.as_ref().is_some_and(|(id, _)| id == &request_id) {
        if let Some((_, cancel)) = chart.take() {
            let _ = cancel.send(true);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_lines_take_the_week_then_later_points_one_a_minute() {
        let mut lines = LiveLines::default();
        lines.replace(&serde_json::json!({
            "accounts": [{ "time": 100, "value": 1.0 }, { "time": 9_000, "value": 9.0 }],
        }));
        // The week replaces what it covers and keeps the point that came after it.
        lines.with_history(&serde_json::json!({
            "accounts": [{ "time": 60, "value": 0.5 }, { "time": 6_000, "value": 6.0 }],
        }));
        assert_eq!(lines.0["accounts"], [(60, 0.5), (6_000, 6.0), (9_000, 9.0)]);
        // An update replaces the point in its minute, or joins the line in order.
        lines.upsert(&BTreeMap::from([(
            "accounts".to_owned(),
            serde_json::json!({ "time": 9_030, "value": 9.5 }),
        )]));
        lines.upsert(&BTreeMap::from([(
            "accounts".to_owned(),
            serde_json::json!({ "time": 7_000, "value": 7.0 }),
        )]));
        assert_eq!(
            lines.0["accounts"],
            [(60, 0.5), (6_000, 6.0), (6_960, 7.0), (9_000, 9.5)]
        );
    }

    #[test]
    fn old_cleanup_cannot_cancel_a_new_market_request() {
        let (sender, receiver) = tokio::sync::watch::channel(false);
        let mut stream = Some(("new".into(), sender));
        cancel_stream(&mut stream, Some("old"));
        assert!(!*receiver.borrow());
        assert!(stream.is_some());
        cancel_stream(&mut stream, Some("new"));
        assert!(*receiver.borrow());
        assert!(stream.is_none());
    }

    #[test]
    fn changing_chart_selection_retains_socket_owner_and_old_cleanup_cannot_stop_it() {
        use providers::holding_market::ChartSelection;
        let (cancel, cancelled) = tokio::sync::watch::channel(false);
        let mut owner = Some(("first".into(), cancel));
        let (chart, selection) = tokio::sync::watch::channel(ChartSelection {
            symbol: "TEST".into(),
            range: 86400,
            request_id: "first".into(),
            warm_symbols: Vec::new(),
        });
        let next = ChartSelection {
            symbol: "OTHER".into(),
            range: 604800,
            request_id: "second".into(),
            warm_symbols: Vec::new(),
        };
        assert!(reuse_holding_chart(&mut owner, Some(&chart), &next));
        assert_eq!(selection.borrow().symbol, "OTHER");
        assert_eq!(selection.borrow().range, 604800);
        cancel_stream(&mut owner, Some("first"));
        assert!(!*cancelled.borrow());
        assert_eq!(owner.as_ref().unwrap().0, "second");
        cancel_stream(&mut owner, Some("second"));
        assert!(*cancelled.borrow());
        assert!(!reuse_holding_chart(&mut owner, Some(&chart), &next));

        let (cancel, _) = tokio::sync::watch::channel(false);
        owner = Some(("portfolio".into(), cancel));
        assert!(!reuse_holding_chart(&mut owner, Some(&chart), &next));
        assert_eq!(owner.unwrap().0, "portfolio");
    }

    #[tokio::test]
    async fn socket_handoff_waits_for_release_and_cancelled_waiters_never_acquire() {
        let socket = tokio::sync::Mutex::new(());
        let active = socket.lock().await;
        let (cancel, receiver) = tokio::sync::watch::channel(false);
        let next = providers::market_stream::socket_lease(&socket, receiver.clone());
        tokio::pin!(next);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(next.as_mut(), &mut context).is_pending());
        cancel.send(true).unwrap();
        assert!(next.await.is_none());
        assert!(providers::market_stream::socket_lease(&socket, receiver)
            .await
            .is_none());
        drop(active);
        let (_cancel, receiver) = tokio::sync::watch::channel(false);
        assert!(providers::market_stream::socket_lease(&socket, receiver)
            .await
            .is_some());
    }

    fn split_market(price: f64, previous_close: f64) -> providers::MarketSnapshots {
        let quote = providers::MarketSnapshot {
            symbol: "TEST".into(),
            price,
            previous_close,
            previous_close_as_of: Some("2026-09-09T20:00:00Z".into()),
            daily_change_pct: (price / previous_close - 1.0) * 100.0,
            weekly_change_pct: None,
            weekly_reference_price: None,
            weekly_reference_date: None,
            as_of: "2026-09-10T15:00:00Z".into(),
        };
        providers::MarketSnapshots {
            snapshots: BTreeMap::from([("TEST".into(), quote)]),
            session: "regular".into(),
            feed: "iex".into(),
            delay_minutes: 0,
            as_of: Some("2026-09-10T15:00:00Z".into()),
            next_transition_at: None,
            poll_interval_ms: None,
            history_feed: "iex".into(),
            history_delay_minutes: 0,
        }
    }

    fn split_snapshot(shares: f64, price: f64) -> Snapshot {
        let mut snapshot: Snapshot =
            serde_json::from_str(include_str!("../../src/data/fixtures/native-finance.json"))
                .unwrap();
        let holding = snapshot
            .holdings
            .iter_mut()
            .find(|holding| holding.ticker == "TEST")
            .unwrap();
        holding.shares = Some(shares);
        holding.price = Some(price);
        holding.value = Some(shares * price);
        snapshot
    }

    /// One share became ten on the quote's day.
    fn ten_for_one() -> Vec<providers::CorporateAction> {
        vec![providers::CorporateAction::Split {
            symbol: "TEST".into(),
            ex_date: chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
            old_rate: 1.0,
            new_rate: 10.0,
        }]
    }

    #[test]
    fn a_split_leaves_stale_shares_at_their_committed_value() {
        let settings = crate::settings::FinanceSettings::default();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap();
        let value = |snapshot: &Snapshot, price: f64| {
            let quotes = live_market(&split_market(price, 1_000.0), snapshot, &ten_for_one());
            project(snapshot, &settings, &quotes.snapshots, false, today)
                .unwrap()
                .holdings
                .into_iter()
                .find(|holding| holding.ticker == "TEST")
                .unwrap()
                .value
        };
        // The broker still reports ten shares at the old price: the quote waits for a refresh.
        assert_eq!(value(&split_snapshot(10.0, 1_000.0), 100.0), Some(10_000.0));
        // Once the shares are a hundred at the new price, the quote applies.
        assert_eq!(value(&split_snapshot(100.0, 100.0), 101.0), Some(10_100.0));
    }

    #[test]
    fn a_backfill_draws_every_minute_and_joins_the_lines_once() {
        let snapshot = split_snapshot(2.0, 100.0);
        let start = session::instant("2026-09-10T13:30:00Z").unwrap();
        let frames: Vec<providers::MarketFrame> = (0..960)
            .map(|minute| {
                let as_of = (start + chrono::Duration::minutes(minute)).to_rfc3339();
                let mut quotes = split_market(100.0 + minute as f64, 100.0).snapshots;
                quotes.get_mut("TEST").unwrap().as_of = as_of.clone();
                providers::MarketFrame {
                    as_of,
                    snapshots: quotes,
                }
            })
            .collect();
        let points = backfill_points(
            &snapshot,
            &crate::settings::FinanceSettings::default(),
            &frames,
            "iex",
            &[],
            chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
        )
        .unwrap();
        assert_eq!(points["net-worth"].len(), 960);
        // Two shares, a dollar higher each minute.
        let value = |index: usize| points["net-worth"][index]["value"].as_f64().unwrap();
        assert!((value(1) - value(0) - 2.0).abs() < 1e-6);
        let mut lines = LiveLines::default();
        lines.replace(&serde_json::json!({ "net-worth": [{ "time": 0, "value": 1.0 }] }));
        lines.merge(&points);
        assert_eq!(lines.0["net-worth"].len(), 961);
        assert_eq!(lines.0["net-worth"][0], (0, 1.0));
    }

    #[test]
    fn a_split_day_change_uses_the_adjusted_previous_close() {
        let quotes = live_market(
            &split_market(101.0, 1_000.0),
            &split_snapshot(100.0, 100.0),
            &ten_for_one(),
        );
        let quote = &quotes.snapshots["TEST"];
        assert!((quote.previous_close - 100.0).abs() < 1e-9);
        assert!((quote.day_change_pct().unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn market_update_interval_defaults_and_stays_bounded() {
        assert_eq!(market_update_interval(None), StdDuration::from_secs(10));
        assert_eq!(market_update_interval(Some(500)), StdDuration::from_secs(1));
        assert_eq!(
            market_update_interval(Some(30_000)),
            StdDuration::from_secs(30)
        );
        assert_eq!(
            market_update_interval(Some(90_000)),
            StdDuration::from_secs(60)
        );
    }
}
