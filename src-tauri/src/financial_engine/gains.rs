//! Realized gains and open lots: trades restated for splits, then replayed once, in order,
//! across every account. Each account sells its oldest shares first. A loss sale in a taxable
//! account is a wash sale when shares of the same ticker are bought in any account within 30
//! days either side: shares still held that were bought in the 30 days before replace it
//! first, then purchases in the 30 days after, oldest first, and each share replaces once.
//! The disallowed loss joins the replacement shares' basis and the shares sold lend them their
//! holding period (IRS Pub. 550), except in a tax-advantaged account, where the loss is lost.
//! Taxes, lots, and the saved trades' estimates all read this one replay.
use super::*;

/// A purchase this close to a loss sale, before or after, replaces the shares sold.
pub(crate) const WASH_DAYS: i64 = 30;

/// The first day a sale of shares whose holding period began on `start` is long-term: more
/// than a year later, counted from the day after `start`, whichever way a short February falls.
pub(crate) fn long_term_on(start: NaiveDate) -> NaiveDate {
    let year = chrono::Months::new(12);
    let anniversary = start
        .checked_add_months(year)
        .and_then(|day| day.succ_opt());
    let from_next_day = start
        .succ_opt()
        .and_then(|day| day.checked_add_months(year));
    anniversary.max(from_next_day).unwrap_or(start)
}

/// Shares still held: one purchase's, or the part of one a wash sale replaced.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OpenLot {
    pub(crate) account_id: String,
    pub(crate) ticker: String,
    /// The purchase the shares came from.
    pub(crate) trade_id: String,
    pub(crate) acquired: NaiveDate,
    /// Earlier than `acquired` when the shares replaced shares a wash sale sold.
    pub(crate) holding_start: NaiveDate,
    pub(crate) units: Decimal,
    /// What the shares cost.
    pub(crate) cost: Decimal,
    /// Losses wash sales disallowed and added to the basis: from sales in this account, and
    /// in others.
    pub(crate) wash_same_account: Decimal,
    pub(crate) wash_other_account: Decimal,
    /// The shares already replaced one sale's.
    replaced: bool,
}

impl OpenLot {
    /// What the shares cost plus the losses added to it.
    pub(crate) fn basis(&self) -> Decimal {
        self.cost + self.wash_same_account + self.wash_other_account
    }

    /// Splits off `units` from the front as a lot of their own, sharing cost by shares.
    fn take(&mut self, units: Decimal) -> OpenLot {
        let share = |value: &mut Decimal| {
            let part = *value * units / self.units;
            *value -= part;
            part
        };
        let mut part = self.clone();
        part.units = units;
        part.cost = share(&mut self.cost);
        part.wash_same_account = share(&mut self.wash_same_account);
        part.wash_other_account = share(&mut self.wash_other_account);
        self.units -= units;
        part
    }
}

/// The shares a sale took from one lot.
#[derive(Clone, Debug)]
pub(crate) struct SoldPart {
    pub(crate) proceeds: Decimal,
    pub(crate) cost: Decimal,
    pub(crate) basis: Decimal,
    pub(crate) long_term: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Sale {
    /// The trade's index among the trades replayed.
    pub(crate) index: usize,
    pub(crate) parts: Vec<SoldPart>,
    /// The part of the loss wash sales disallowed, positive.
    pub(crate) disallowed: Decimal,
    /// The purchases whose shares replaced the shares sold.
    pub(crate) replacements: Vec<String>,
    /// A replacement in a tax-advantaged account, so that part of the loss never returns.
    pub(crate) permanent: bool,
}

impl Sale {
    /// The gain's short- and long-term parts against what the shares cost, or against their
    /// basis with the disallowed loss returned to the parts that lost, in proportion.
    pub(crate) fn gains(&self, taxed: bool) -> (Decimal, Decimal) {
        let part = |long_term: bool| {
            self.parts
                .iter()
                .filter(|part| part.long_term == long_term)
                .map(|part| part.proceeds - if taxed { part.basis } else { part.cost })
                .sum::<Decimal>()
        };
        let (mut short, mut long) = (part(false), part(true));
        let losing = short.min(Decimal::ZERO) + long.min(Decimal::ZERO);
        if taxed && losing < Decimal::ZERO {
            let to_short = self.disallowed * short.min(Decimal::ZERO) / losing;
            short += to_short;
            long += self.disallowed - to_short;
        }
        (short, long)
    }

    /// The loss before any is disallowed, negative, or zero for a gain.
    pub(crate) fn loss(&self) -> Decimal {
        self.parts
            .iter()
            .map(|part| part.proceeds - part.basis)
            .sum::<Decimal>()
            .min(Decimal::ZERO)
    }
}

/// Sales whose position the history explains, in trade order, and the lots still held, oldest
/// first. A position that sells more than it bought, or has a trade without its units, amount,
/// or day, is unexplained: none of its sales or lots are here.
pub(crate) struct Replay {
    pub(crate) sales: Vec<Sale>,
    pub(crate) open: Vec<OpenLot>,
}

/// A taxable loss sale whose replacement shares aren't all found yet.
struct Pending {
    sale: usize,
    date: NaiveDate,
    account_id: String,
    loss_per_share: Decimal,
    /// The shares still to replace, with the days each was held, oldest first.
    left: VecDeque<(Decimal, i64)>,
}

/// Makes as many of `lots[at]`'s shares as `pending` still needs its replacements, and returns
/// where the lots after them start.
fn replace(
    lots: &mut Vec<OpenLot>,
    mut at: usize,
    pending: &mut Pending,
    sale: &mut Sale,
    taxable: &dyn Fn(&str) -> bool,
) -> usize {
    while let Some((left, held)) = pending.left.front_mut() {
        let Some(lot) = lots.get_mut(at).filter(|lot| !lot.replaced) else {
            break;
        };
        let units = (*left).min(lot.units);
        let split = units < lot.units;
        if split {
            let part = lot.take(units);
            lots.insert(at, part);
        }
        let lot = &mut lots[at];
        lot.replaced = true;
        let added = pending.loss_per_share * units;
        if taxable(&lot.account_id) {
            if lot.account_id == pending.account_id {
                lot.wash_same_account += added;
            } else {
                lot.wash_other_account += added;
            }
            lot.holding_start = lot.acquired - Duration::days(*held);
        } else {
            sale.permanent = true;
        }
        sale.disallowed += added;
        if !sale.replacements.contains(&lot.trade_id) {
            sale.replacements.push(lot.trade_id.clone());
        }
        *left -= units;
        if left.is_zero() {
            pending.left.pop_front();
        }
        at += 1;
        // The rest of the lot, if any, is next; another lot needs its own window checked.
        if !split {
            break;
        }
    }
    at
}

/// Replays `trades`; `taxable` says which accounts' sales are taxed.
pub(crate) fn replay(trades: &[Trade], taxable: &dyn Fn(&str) -> bool) -> Replay {
    let ticker = |trade: &Trade| {
        trade
            .ticker
            .as_deref()
            .map(|ticker| ticker.trim().to_ascii_uppercase())
            .filter(|ticker| !ticker.is_empty())
    };
    // A trade read: buy or sell, shares, money, and day.
    let read = |trade: &Trade| {
        let kind = trade.r#type.to_ascii_uppercase();
        let buy = kind.contains("BUY") || kind.contains("REINVEST");
        if !buy && !kind.contains("SELL") {
            return None;
        }
        // SnapTrade signs a sale's units negative; the type already says which way.
        let units = trade
            .units
            .and_then(decimal_f64)
            .map(|units| units.abs())
            .filter(|units| !units.is_zero())?;
        let amount = decimal_f64(trade.amount)
            .map(|amount| amount.abs())
            .filter(|amount| !amount.is_zero())
            .or_else(|| Some(trade.price.and_then(decimal_f64)?.abs() * units))?;
        let date = NaiveDate::parse_from_str(trade.date.get(..10)?, "%Y-%m-%d").ok()?;
        Some((buy, units, amount, date))
    };
    let mut order = (0..trades.len()).collect::<Vec<_>>();
    order.sort_by(|left, right| {
        (&trades[*left].date, &trades[*left].id).cmp(&(&trades[*right].date, &trades[*right].id))
    });
    // Positions the history can't explain, found before any sale is replayed.
    let mut held = BTreeMap::<(&str, String), Decimal>::new();
    let mut unexplained = BTreeSet::<(&str, String)>::new();
    for index in &order {
        let trade = &trades[*index];
        let Some(symbol) = ticker(trade) else {
            continue;
        };
        let key = (trade.account_id.as_str(), symbol);
        match read(trade) {
            Some((true, units, ..)) => *held.entry(key).or_default() += units,
            Some((false, units, ..)) if held.get(&key).is_some_and(|held| *held >= units) => {
                *held.entry(key).or_default() -= units;
            }
            _ => {
                unexplained.insert(key);
            }
        }
    }

    // Each ticker's lots, oldest first across accounts, and its loss sales still open.
    let mut lots = BTreeMap::<String, Vec<OpenLot>>::new();
    let mut pending = BTreeMap::<String, Vec<Pending>>::new();
    let mut sales = Vec::<Sale>::new();
    for index in order {
        let trade = &trades[index];
        let (Some(symbol), Some((buy, units, amount, date))) = (ticker(trade), read(trade)) else {
            continue;
        };
        let explained = !unexplained.contains(&(trade.account_id.as_str(), symbol.clone()));
        let ticker_lots = lots.entry(symbol.clone()).or_default();
        let waiting = pending.entry(symbol.clone()).or_default();
        waiting.retain(|sale| (date - sale.date).num_days() <= WASH_DAYS);
        if buy {
            ticker_lots.push(OpenLot {
                account_id: trade.account_id.clone(),
                ticker: symbol,
                trade_id: trade.id.clone(),
                acquired: date,
                holding_start: date,
                units,
                cost: amount,
                wash_same_account: Decimal::ZERO,
                wash_other_account: Decimal::ZERO,
                replaced: false,
            });
            let at = ticker_lots.len() - 1;
            for loss in waiting.iter_mut() {
                let at = (at..ticker_lots.len())
                    .find(|at| !ticker_lots[*at].replaced)
                    .unwrap_or(ticker_lots.len());
                replace(ticker_lots, at, loss, &mut sales[loss.sale], taxable);
            }
            waiting.retain(|sale| !sale.left.is_empty());
            continue;
        }
        // The account's oldest shares go first.
        let mut parts = Vec::new();
        let mut held_days = VecDeque::new();
        let mut remaining = units;
        let mut at = 0;
        while remaining > Decimal::ZERO && at < ticker_lots.len() {
            if ticker_lots[at].account_id != trade.account_id {
                at += 1;
                continue;
            }
            let lot = &mut ticker_lots[at];
            let used = remaining.min(lot.units);
            let sold = if used < lot.units {
                lot.take(used)
            } else {
                ticker_lots.remove(at)
            };
            parts.push(SoldPart {
                proceeds: amount * used / units,
                cost: sold.cost,
                basis: sold.basis(),
                long_term: date >= long_term_on(sold.holding_start),
            });
            held_days.push_back((used, (date - sold.holding_start).num_days()));
            remaining -= used;
        }
        if !explained {
            continue;
        }
        let mut sale = Sale {
            index,
            parts,
            disallowed: Decimal::ZERO,
            replacements: Vec::new(),
            permanent: false,
        };
        let loss = sale.loss();
        if loss < Decimal::ZERO && taxable(&trade.account_id) {
            let mut loss = Pending {
                sale: sales.len(),
                date,
                account_id: trade.account_id.clone(),
                loss_per_share: -loss / units,
                left: held_days,
            };
            // Shares still held that were bought in the 30 days before replace it first.
            let mut at = 0;
            while !loss.left.is_empty() && at < ticker_lots.len() {
                let lot = &ticker_lots[at];
                if lot.replaced || (date - lot.acquired).num_days() > WASH_DAYS {
                    at += 1;
                    continue;
                }
                at = replace(ticker_lots, at, &mut loss, &mut sale, taxable);
            }
            if !loss.left.is_empty() {
                waiting.push(loss);
            }
        }
        sales.push(sale);
    }
    Replay {
        sales,
        open: lots
            .into_values()
            .flatten()
            .filter(|lot| !unexplained.contains(&(lot.account_id.as_str(), lot.ticker.clone())))
            .collect(),
    }
}

/// Whether a position's open lots match what the account holds in units and cost basis,
/// within rounding. Brokers add a wash sale's disallowed loss to the basis within one account;
/// whether a provider's figure includes it is unknown, so either figure matches.
fn explains(lots: &[&OpenLot], holdings: &[Holding], account_id: &str, ticker: &str) -> bool {
    let imported_units = lots.iter().map(|lot| lot.units).sum::<Decimal>();
    let cost = lots.iter().map(|lot| lot.cost).sum::<Decimal>();
    let adjusted = cost
        + lots
            .iter()
            .map(|lot| lot.wash_same_account)
            .sum::<Decimal>();
    let positions = positions(holdings, account_id, ticker).collect::<Vec<_>>();
    let current_units = positions
        .iter()
        .filter_map(|holding| holding.shares.and_then(decimal_f64))
        .sum::<Decimal>();
    let costs = positions
        .iter()
        .map(|holding| holding.cost_basis.and_then(decimal_f64))
        .collect::<Vec<_>>();
    let current_basis = costs.iter().flatten().sum::<Decimal>();
    let basis_complete = costs.iter().all(Option::is_some);
    let unit_difference = (imported_units - current_units).abs();
    let average_unit_cost = if imported_units.is_zero() {
        Decimal::ZERO
    } else {
        cost.abs() / imported_units
    };
    // SnapTrade activity units can be rounded to 3 decimals while positions retain 4.
    let basis_tolerance = Decimal::new(11, 3) + unit_difference * average_unit_cost;
    basis_complete
        && unit_difference <= Decimal::new(5, 4)
        && [cost, adjusted]
            .iter()
            .any(|basis| (*basis - current_basis).abs() <= basis_tolerance)
}

/// A stock split: on `ex_date` each share became `ratio` shares.
pub(super) struct Split {
    pub(super) symbol: String,
    pub(super) ex_date: NaiveDate,
    pub(super) ratio: Decimal,
}

pub(super) fn splits(actions: &[CorporateAction]) -> Vec<Split> {
    actions
        .iter()
        .filter_map(|action| {
            let CorporateAction::Split {
                symbol,
                ex_date,
                old_rate,
                new_rate,
            } = action
            else {
                return None;
            };
            let positive = |rate: f64| decimal_f64(rate).filter(|rate| *rate > Decimal::ZERO);
            Some(Split {
                symbol: symbol.to_ascii_uppercase(),
                ex_date: *ex_date,
                ratio: positive(*new_rate)? / positive(*old_rate)?,
            })
        })
        .collect()
}

/// Restates trades recorded before a split in today's shares. Some brokers restate their
/// history and some don't, so a position is restated only when the restated trades explain
/// the shares held and the recorded ones don't; history a broker already adjusted is never
/// adjusted twice, and one neither version explains is left as recorded.
pub(super) fn adjust_for_splits(trades: &mut [Trade], holdings: &[Holding], splits: &[Split]) {
    let mut groups = BTreeMap::<(String, String), Vec<usize>>::new();
    for (index, trade) in trades.iter().enumerate() {
        let Some(ticker) = &trade.ticker else {
            continue;
        };
        groups
            .entry((trade.account_id.clone(), ticker.trim().to_ascii_uppercase()))
            .or_default()
            .push(index);
    }
    let tolerance = Decimal::new(5, 4);
    for ((account, ticker), indices) in groups {
        let factor = |trade: &Trade| {
            let date = NaiveDate::parse_from_str(&trade.date, "%Y-%m-%d").ok();
            splits
                .iter()
                .filter(|split| {
                    split.symbol == ticker && date.is_some_and(|date| date < split.ex_date)
                })
                .map(|split| split.ratio)
                .product::<Decimal>()
        };
        // A buy or sell without its units can't explain the shares held either way.
        let signed = |trade: &Trade| {
            let kind = trade.r#type.to_ascii_uppercase();
            let units = || trade.units.and_then(decimal_f64);
            if kind.contains("BUY") || kind.contains("REINVEST") {
                units()
            } else if kind.contains("SELL") {
                units().map(|units| -units)
            } else {
                Some(Decimal::ZERO)
            }
        };
        if indices
            .iter()
            .all(|index| factor(&trades[*index]) == Decimal::ONE)
        {
            continue;
        }
        let Some(recorded) = indices
            .iter()
            .map(|index| signed(&trades[*index]))
            .sum::<Option<Decimal>>()
        else {
            continue;
        };
        let Some(restated) = indices
            .iter()
            .map(|index| Some(signed(&trades[*index])? * factor(&trades[*index])))
            .sum::<Option<Decimal>>()
        else {
            continue;
        };
        let held = positions(holdings, &account, &ticker)
            .filter_map(|holding| holding.shares.and_then(decimal_f64))
            .sum::<Decimal>();
        if (restated - held).abs() > tolerance || (recorded - held).abs() <= tolerance {
            continue;
        }
        for index in indices {
            let ratio = factor(&trades[index]);
            if ratio == Decimal::ONE {
                continue;
            }
            let trade = &mut trades[index];
            trade.units = trade
                .units
                .and_then(decimal_f64)
                .map(|units| scaled(units * ratio, 8));
            trade.price = trade
                .price
                .and_then(decimal_f64)
                .map(|price| scaled(price / ratio, 8));
            trade.split_ratio = Some(scaled(ratio, 8));
        }
    }
}

/// An account's positions in one ticker.
fn positions<'a>(
    holdings: &'a [Holding],
    account_id: &'a str,
    ticker: &'a str,
) -> impl Iterator<Item = &'a Holding> {
    holdings.iter().filter(move |holding| {
        holding.account_id == account_id && holding.ticker.eq_ignore_ascii_case(ticker)
    })
}

/// Each sale's gain against what its shares cost. `complete` says whether an account's saved
/// trades are its whole history; gains are estimated only there, and only for positions the
/// open lots explain. `taxable` says which accounts' losses wash sales can disallow, which
/// moves replacement shares' holding period.
pub(super) fn add_estimated_realized_gains(
    trades: &mut [Trade],
    holdings: &[Holding],
    complete: &dyn Fn(&str) -> bool,
    taxable: &dyn Fn(&str) -> bool,
) {
    let Replay { sales, open } = replay(trades, taxable);
    for sale in sales {
        let trade = &trades[sale.index];
        let ticker = trade
            .ticker
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        let lots = open
            .iter()
            .filter(|lot| lot.account_id == trade.account_id && lot.ticker == ticker)
            .collect::<Vec<_>>();
        if !complete(&trade.account_id) || !explains(&lots, holdings, &trade.account_id, &ticker) {
            continue;
        }
        let basis = sale.parts.iter().map(|part| part.cost).sum::<Decimal>();
        let (short, long) = sale.gains(false);
        let gain = short + long;
        let trade = &mut trades[sale.index];
        trade.realized_cost_basis = Some(money(basis));
        trade.estimated_realized_gain = Some(money(gain));
        // The short-term part is the remainder, so the two parts sum to the gain exactly.
        let long_term = rounded(long);
        trade.estimated_long_term_gain = Some(money(long_term));
        trade.estimated_short_term_gain = Some(money(rounded(gain) - long_term));
        trade.estimated_realized_gain_pct =
            (!basis.is_zero()).then(|| scaled(gain / basis.abs() * Decimal::ONE_HUNDRED, 4));
        trade.realized_gain_method = Some("estimated-fifo".into());
    }
}

pub(super) fn reconciled_acquisitions(
    holding: &PlaidHolding,
    ticker: &str,
    activities: &BTreeMap<String, Vec<SnapActivity>>,
) -> Vec<Acquisition> {
    let reconciles = |events: &[Acquisition]| {
        let total: Decimal = events.iter().map(|event| event.quantity).sum();
        let tolerance = (holding.quantity.abs() * Decimal::new(1, 4)).max(Decimal::new(1, 3));
        (total - holding.quantity).abs() <= tolerance
    };
    let lots = holding
        .tax_lots
        .iter()
        .filter_map(|lot| {
            let quantity = lot.quantity?;
            (quantity > Decimal::ZERO).then_some(Acquisition {
                date: iso_date(lot.original_purchase_datetime.as_deref())?,
                quantity,
            })
        })
        .collect::<Vec<_>>();
    if !lots.is_empty() && reconciles(&lots) {
        return lots;
    }
    let transfers = activities
        .values()
        .flatten()
        .filter_map(|activity| {
            let (allocated, quantity) = share_allocation(activity)?;
            allocated
                .eq_ignore_ascii_case(ticker)
                .then_some(Acquisition {
                    date: activity.date()?,
                    quantity,
                })
        })
        .collect::<Vec<_>>();
    if reconciles(&transfers) {
        transfers
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn trade(id: usize, kind: &str, date: NaiveDate, units: f64, amount: f64) -> Trade {
        serde_json::from_value(serde_json::json!({
            "id": format!("t{id:03}"), "type": kind, "date": date.to_string(), "amount": amount,
            "account": "Brokerage", "accountId": "broker", "ticker": "EXMP",
            "description": null, "units": units, "price": amount / units,
        }))
        .unwrap()
    }

    fn holding(shares: f64, cost_basis: f64) -> Holding {
        serde_json::from_value(serde_json::json!({
            "ticker": "EXMP", "name": "Example Fund", "accountId": "broker", "shares": shares,
            "price": 10.0, "value": shares * 10.0, "costBasis": cost_basis,
            "dailyChangePct": null, "totalChangePct": null, "color": "#000000",
        }))
        .unwrap()
    }

    /// A generated history in today's shares: buys of whole multiples of six shares, and sales
    /// that never sell more than is held, two weeks apart from 2024-01-02. Returns the trades
    /// and what stays held, in shares and basis.
    fn history(seed: u64) -> (Vec<Trade>, f64, Decimal) {
        let mut state = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1;
        let mut next = move |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        let mut lots: VecDeque<(Decimal, Decimal)> = VecDeque::new();
        let mut trades = Vec::new();
        for index in 0..24 {
            let date = day("2024-01-02") + chrono::Duration::days(14 * index as i64);
            let held: Decimal = lots.iter().map(|(units, _)| *units).sum();
            let units = Decimal::from(6 * (1 + next(5)));
            let amount = units * Decimal::from(5 + next(20));
            if held >= units && next(3) == 0 {
                trades.push(trade(
                    index,
                    "SELL",
                    date,
                    units.try_into().unwrap(),
                    amount.try_into().unwrap(),
                ));
                let mut remaining = units;
                while remaining > Decimal::ZERO {
                    let (available, cost) = lots.pop_front().unwrap();
                    let used = available.min(remaining);
                    if available > used {
                        lots.push_front((available - used, cost));
                    }
                    remaining -= used;
                }
            } else {
                trades.push(trade(
                    index,
                    "BUY",
                    date,
                    units.try_into().unwrap(),
                    amount.try_into().unwrap(),
                ));
                lots.push_back((units, amount / units));
            }
        }
        let shares = lots.iter().map(|(units, _)| *units).sum::<Decimal>();
        let basis = lots
            .iter()
            .map(|(units, cost)| *units * *cost)
            .sum::<Decimal>();
        (trades, shares.try_into().unwrap(), basis)
    }

    /// Each sale's estimated gain, by trade id.
    fn gains(trades: &[Trade]) -> Vec<(String, Option<f64>, Option<f64>)> {
        trades
            .iter()
            .filter(|trade| trade.r#type == "SELL")
            .map(|trade| {
                (
                    trade.id.clone(),
                    trade.estimated_realized_gain,
                    trade.estimated_long_term_gain,
                )
            })
            .collect()
    }

    #[test]
    fn gains_are_the_same_wherever_a_split_falls_and_however_the_broker_records_it() {
        for seed in 1..=10 {
            let (today, shares, basis) = history(seed);
            let holdings = [holding(shares, basis.try_into().unwrap())];
            let mut expected = today.clone();
            add_estimated_realized_gains(&mut expected, &holdings, &|_| true, &|_| true);
            let expected = gains(&expected);
            assert!(
                expected.iter().all(|(_, gain, _)| gain.is_some()),
                "seed {seed}"
            );
            // Realized gains plus what stays held account for every dollar in and out.
            let realized: Decimal = expected
                .iter()
                .map(|(_, gain, _)| decimal_f64(gain.unwrap()).unwrap())
                .sum();
            let paid: Decimal = today
                .iter()
                .map(|trade| {
                    let amount = decimal_f64(trade.amount).unwrap();
                    if trade.r#type == "SELL" {
                        amount
                    } else {
                        -amount
                    }
                })
                .sum();
            assert_eq!(
                rounded(realized - paid - basis),
                Decimal::ZERO,
                "seed {seed}"
            );

            for ratio in [2, 3] {
                for position in 1..today.len() {
                    let ex_date =
                        NaiveDate::parse_from_str(&today[position].date, "%Y-%m-%d").unwrap();
                    let split = Split {
                        symbol: "EXMP".into(),
                        ex_date,
                        ratio: Decimal::from(ratio),
                    };
                    // The broker reports trades from before the split unadjusted.
                    let mut recorded = today
                        .iter()
                        .enumerate()
                        .map(|(index, trade)| {
                            let mut trade = trade.clone();
                            if index < position {
                                trade.units = trade.units.map(|units| units / ratio as f64);
                                trade.price = trade.price.map(|price| price * ratio as f64);
                            }
                            trade
                        })
                        .collect::<Vec<_>>();
                    adjust_for_splits(&mut recorded, &holdings, std::slice::from_ref(&split));
                    add_estimated_realized_gains(&mut recorded, &holdings, &|_| true, &|_| true);
                    assert_eq!(
                        gains(&recorded),
                        expected,
                        "seed {seed}, 1:{ratio} at {position}"
                    );
                    // History the broker already adjusted for the split isn't adjusted again.
                    let mut restated = today.clone();
                    adjust_for_splits(&mut restated, &holdings, std::slice::from_ref(&split));
                    assert!(restated.iter().all(|trade| trade.split_ratio.is_none()));
                }
            }
        }
    }

    #[test]
    fn a_sale_of_more_than_is_held_leaves_every_sale_unestimated() {
        for seed in 1..=10 {
            let (mut trades, shares, basis) = history(seed);
            let Some(sale) = trades.iter().position(|trade| trade.r#type == "SELL") else {
                continue;
            };
            let held_then: f64 = trades[..sale]
                .iter()
                .map(|trade| trade.units.unwrap() * if trade.r#type == "SELL" { -1.0 } else { 1.0 })
                .sum();
            trades[sale].units = Some(held_then + 6.0);
            add_estimated_realized_gains(
                &mut trades,
                &[holding(shares, basis.try_into().unwrap())],
                &|_| true,
                &|_| true,
            );
            assert!(
                gains(&trades).iter().all(|(_, gain, _)| gain.is_none()),
                "seed {seed}: a sale beyond what was held was estimated"
            );
        }

        // Selling what's held empties the lots exactly; one more share is beyond them.
        let mut trades = vec![
            trade(0, "BUY", day("2025-01-02"), 10.0, 50.0),
            trade(1, "SELL", day("2025-02-03"), 4.0, 40.0),
            trade(2, "SELL", day("2025-02-04"), 6.0, 60.0),
        ];
        let result = replay(&trades, &|_| true);
        assert!(result.open.is_empty() && result.sales.len() == 2);
        trades.push(trade(3, "SELL", day("2025-02-05"), 1.0, 10.0));
        let result = replay(&trades, &|_| true);
        assert!(result.open.is_empty() && result.sales.is_empty());
    }

    #[test]
    fn long_term_starts_the_day_after_a_year() {
        for (start, long_term) in [
            ("2023-02-28", "2024-03-01"),
            ("2024-02-28", "2025-03-01"),
            ("2024-02-29", "2025-03-01"),
            ("2025-01-05", "2026-01-06"),
            ("2025-03-15", "2026-03-16"),
        ] {
            assert_eq!(long_term_on(day(start)), day(long_term), "{start}");
        }

        // One sale across a lot a year and a day old and one bought later: only the first
        // lot's share of the gain is long-term.
        let sale = |date: &str, units: f64, amount: f64, lots: &[(&str, f64)]| {
            let mut trades = lots
                .iter()
                .enumerate()
                .map(|(id, (bought, cost))| trade(id, "BUY", day(bought), 10.0, *cost))
                .collect::<Vec<_>>();
            trades.push(trade(9, "SELL", day(date), units, amount));
            replay(&trades, &|_| true).sales.remove(0).gains(false)
        };
        let lots = [("2025-01-10", 100.0), ("2025-06-10", 200.0)];
        assert_eq!(
            sale("2026-01-11", 20.0, 600.0, &lots),
            (Decimal::from(100), Decimal::from(200))
        );
        // A day earlier, none of it is.
        assert_eq!(
            sale("2026-01-10", 10.0, 300.0, &lots[..1]),
            (Decimal::from(200), Decimal::ZERO)
        );
    }

    /// A trade of EXMP at `price` a share.
    fn at(id: usize, kind: &str, date: &str, units: f64, price: f64) -> Trade {
        trade(id, kind, day(date), units, units * price)
    }

    fn cents(value: Decimal) -> f64 {
        money(value)
    }

    #[test]
    fn a_disallowed_loss_returns_when_the_replacement_is_sold() {
        let trades = [
            at(0, "BUY", "2025-03-03", 10.0, 100.0),
            at(1, "SELL", "2026-06-01", 10.0, 60.0),
            at(2, "BUY", "2026-06-15", 10.0, 60.0),
            at(3, "SELL", "2026-12-01", 10.0, 60.0),
        ];
        let result = replay(&trades, &|_| true);
        let (first, second) = (&result.sales[0], &result.sales[1]);
        assert_eq!(cents(first.disallowed), 400.0);
        assert_eq!(first.replacements, ["t002"]);
        // The first sale's loss is disallowed whole; the second returns it, long-term.
        assert_eq!(first.gains(true), (Decimal::ZERO, Decimal::ZERO));
        let (short, long) = second.gains(true);
        assert_eq!((cents(short), cents(long)), (0.0, -400.0));
        // What the shares cost is unchanged: the second sale made nothing.
        assert_eq!(second.gains(false), (Decimal::ZERO, Decimal::ZERO));
    }

    #[test]
    fn a_replacement_lot_carries_the_loss_and_the_holding_period() {
        let trades = [
            at(0, "BUY", "2025-03-03", 10.0, 100.0),
            at(1, "SELL", "2026-06-01", 10.0, 60.0),
            at(2, "BUY", "2026-06-15", 10.0, 60.0),
        ];
        let lot = &replay(&trades, &|_| true).open[0];
        assert_eq!(lot.units, Decimal::from(10));
        assert_eq!(cents(lot.basis()), 1_000.0);
        assert_eq!(cents(lot.wash_same_account), 400.0);
        // Held 455 days before the sale, so its holding period starts 455 days before June 15.
        assert_eq!(lot.holding_start, day("2025-03-17"));
        assert_eq!(lot.acquired, day("2026-06-15"));
    }

    #[test]
    fn a_partial_replacement_adjusts_only_the_shares_replaced() {
        let trades = [
            at(0, "BUY", "2025-03-03", 10.0, 100.0),
            at(1, "SELL", "2026-06-01", 10.0, 60.0),
            at(2, "BUY", "2026-06-15", 4.0, 60.0),
        ];
        let result = replay(&trades, &|_| true);
        assert_eq!(cents(result.sales[0].disallowed), 160.0);
        assert_eq!(result.open.len(), 1);
        assert_eq!(result.open[0].units, Decimal::from(4));
        assert_eq!(cents(result.open[0].basis()), 400.0);
        // A buy replacing part of a loss is split: only its replaced shares carry the loss.
        let trades = [
            at(0, "BUY", "2025-03-03", 4.0, 100.0),
            at(1, "SELL", "2026-06-01", 4.0, 60.0),
            at(2, "BUY", "2026-06-15", 10.0, 60.0),
        ];
        let open = replay(&trades, &|_| true).open;
        let lots = open
            .iter()
            .map(|lot| (lot.units, cents(lot.basis()), lot.holding_start))
            .collect::<Vec<_>>();
        assert_eq!(
            lots,
            [
                (Decimal::from(4), 400.0, day("2025-03-17")),
                (Decimal::from(6), 360.0, day("2026-06-15")),
            ]
        );
    }

    #[test]
    fn an_ira_replacement_gets_no_basis() {
        let mut trades = vec![
            at(0, "BUY", "2025-03-03", 10.0, 100.0),
            at(1, "SELL", "2026-06-01", 10.0, 60.0),
            at(2, "BUY", "2026-06-15", 10.0, 60.0),
            at(3, "SELL", "2026-12-01", 10.0, 60.0),
        ];
        for trade in &mut trades[2..] {
            trade.account_id = "ira".into();
        }
        let result = replay(&trades, &|id| id != "ira");
        let first = &result.sales[0];
        assert!(first.permanent);
        assert_eq!(cents(first.disallowed), 400.0);
        assert_eq!(first.gains(true), (Decimal::ZERO, Decimal::ZERO));
        // The IRA's shares cost what was paid and start their own holding period.
        assert_eq!(result.sales[1].gains(true), (Decimal::ZERO, Decimal::ZERO));
        trades.pop();
        let lot = &replay(&trades, &|id| id != "ira").open[0];
        assert_eq!(
            (cents(lot.basis()), lot.holding_start),
            (600.0, day("2026-06-15"))
        );
    }

    #[test]
    fn a_sell_with_negative_units_is_a_sale_of_that_many() {
        let lots = |units: f64| {
            let trades = [
                at(0, "BUY", "2026-01-05", 10.0, 50.0),
                trade(1, "SELL", day("2026-03-02"), units, 240.0),
            ];
            replay(&trades, &|_| true).open
        };
        assert_eq!(lots(-4.0), lots(4.0));
        assert_eq!(lots(4.0)[0].units, Decimal::from(6));
    }
}
