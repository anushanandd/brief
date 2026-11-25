import { savedDay } from './dates'
import { formatCurrency, formatPercent, formatActivityName, formatInstant } from './format'
import type { FinanceSnapshot, ListedEvent } from './schema'
import { formatActivityDate, transactionDateKey } from './spending'
import { isSpendingTransaction, transactionMarkKind } from './transaction-kind'

const DAY_SECONDS = 24 * 60 * 60

export type ChartEventKind = 'income' | 'expense' | 'transfer' | 'buy' | 'sale' | 'event'

export type ChartEvent = {
  id: string
  date: string
  kind: ChartEventKind
  title: string
  amount?: number
  profitLossPct?: number
  // Sourced events have no direction of their own; their markers stay neutral.
  direction: 'in' | 'out' | 'none'
  accountId?: string
  note?: string
  score: number
}

export type ChartEventGroup = {
  id: string
  date: string
  events: ChartEvent[]
  score: number
}

function chartAccountIds(data: FinanceSnapshot, accountId: string) {
  if (accountId === 'net-worth') return undefined
  if (accountId === 'total') {
    return new Set(
      data.brokeragePerformance
        .map((performance) => performance.accountId)
        .filter((id) => id !== 'total'),
    )
  }
  return new Set([
    accountId,
    ...Object.entries(data.accountLinks ?? {}).flatMap(([plaidId, snaptradeId]) =>
      snaptradeId === accountId ? [plaidId] : [],
    ),
  ])
}

function eventLimit(windowSeconds: number) {
  if (!windowSeconds) return 12
  if (windowSeconds <= 7 * DAY_SECONDS) return 7
  if (windowSeconds <= 31 * DAY_SECONDS) return 10
  return 12
}

const eventTime = (value: string) => formatInstant(value)

/**
 * The summary's ranked events as chart markers, each with its three times: when it happened,
 * when it was published, and when Brief saved it. Ledger events are already the activity's.
 */
export function summaryChartEvents(events: ListedEvent[]): ChartEvent[] {
  return events
    .filter((event) => event.family !== 'ledger')
    .map((event, index) => ({
      id: `summary:${event.id}`,
      date: event.session,
      kind: 'event' as const,
      title: event.ticker ? `${event.ticker} ${event.title}` : event.title,
      direction: 'none' as const,
      note: [
        event.at ? `happened ${eventTime(event.at)}` : null,
        event.publishedAt ? `published ${eventTime(event.publishedAt)}` : null,
        `saved ${eventTime(event.ingestedAt)}`,
      ]
        .filter(Boolean)
        .join(', '),
      // Listed in Rust's rank order; the first outranks any one activity.
      score: 4 - index / Math.max(1, events.length),
    }))
}

export function buildChartEventGroups(
  data: FinanceSnapshot,
  accountId: string,
  windowSeconds: number,
  extra: ChartEvent[] = [],
  /** The day the chart ends on when scrolled back; the snapshot's day otherwise. */
  endDate?: string,
): ChartEventGroup[] {
  const relevantAccounts = chartAccountIds(data, accountId)
  const includesAccount = (id?: string) => !relevantAccounts || (!!id && relevantAccounts.has(id))
  const month = savedDay(data).slice(0, 7)
  const spent = data.insights?.activityMonths.find(({ period }) => period === month)?.spent ?? 0
  const transactionThreshold = Math.max(500, Math.abs(spent) * 0.1)
  const transferThreshold = Math.max(1_000, Math.abs(data.netWorth) * 0.005)
  const events: ChartEvent[] = []
  const transferPairs = new Map<string, string>()

  for (const transaction of data.transactions) {
    if (transaction.pending || !includesAccount(transaction.accountId)) continue
    const date = transactionDateKey(transaction.postedOn ?? transaction.date)
    if (!date) continue
    const mark = transactionMarkKind(transaction)
    const amount = Math.abs(transaction.amount)
    const kind =
      ['income', 'interest', 'dividend'].includes(mark) && transaction.amount > 0
        ? 'income'
        : (mark === 'transfer' || mark === 'payment') && amount >= transferThreshold
          ? 'transfer'
          : isSpendingTransaction(transaction) && amount >= transactionThreshold
            ? 'expense'
            : undefined
    if (!kind || (kind === 'income' && amount < 500)) continue
    const threshold = kind === 'transfer' ? transferThreshold : transactionThreshold
    if (transaction.transferPairId)
      transferPairs.set(
        `transaction:${transaction.id}`,
        `transaction:${transaction.transferPairId}`,
      )
    events.push({
      id: `transaction:${transaction.id}`,
      date,
      kind,
      title: transaction.merchant,
      amount: transaction.amount,
      direction: transaction.amount > 0 ? 'in' : 'out',
      accountId: transaction.accountId,
      score: amount / threshold,
    })
  }

  for (const trade of data.trades) {
    const type = trade.type.toLocaleUpperCase()
    const direction = type.includes('SELL') ? 'out' : type.includes('BUY') ? 'in' : undefined
    if (!includesAccount(trade.accountId) || !direction) continue
    events.push({
      id: `trade:${trade.id}`,
      date: trade.date,
      kind: direction === 'out' ? 'sale' : 'buy',
      title: `${direction === 'out' ? 'Sold' : 'Bought'} ${trade.ticker ?? 'security'}`,
      amount: Math.abs(trade.amount),
      profitLossPct:
        direction === 'out' ? (trade.estimatedRealizedGainPct ?? undefined) : undefined,
      direction,
      accountId: trade.accountId,
      score: 1 + Math.abs(trade.amount) / 1_000,
    })
  }

  for (const event of events) {
    if (event.kind !== 'transfer' || (event.amount ?? 0) >= 0 || !event.accountId) continue
    const transferTime = Date.parse(`${event.date}T12:00:00Z`)
    const nearbySale = events.find(
      (candidate) =>
        candidate.kind === 'sale' &&
        candidate.accountId === event.accountId &&
        transferTime >= Date.parse(`${candidate.date}T12:00:00Z`) &&
        transferTime - Date.parse(`${candidate.date}T12:00:00Z`) <= 5 * DAY_SECONDS * 1_000,
    )
    if (nearbySale) event.note = `Near ${nearbySale.title.toLocaleLowerCase()}`
  }

  // Both legs of a move between your accounts, as Rust paired them, show as one marker.
  const pairedTransfers = new Set<string>()
  const internalTransfers: ChartEvent[] = []
  if (!relevantAccounts) {
    const byId = new Map(events.map((event) => [event.id, event]))
    for (const outgoing of events) {
      if (outgoing.kind !== 'transfer' || (outgoing.amount ?? 0) >= 0) continue
      const pair = transferPairs.get(outgoing.id)
      const incoming = pair ? byId.get(pair) : undefined
      if (incoming?.kind !== 'transfer' || (incoming.amount ?? 0) <= 0) continue
      pairedTransfers.add(outgoing.id)
      pairedTransfers.add(incoming.id)
      internalTransfers.push({
        id: `internal-transfer:${incoming.id}:${outgoing.id}`,
        date: incoming.date > outgoing.date ? incoming.date : outgoing.date,
        kind: 'transfer',
        title: 'Internal transfer',
        amount: Math.abs(incoming.amount ?? 0),
        direction: 'in',
        score: Math.max(incoming.score, outgoing.score),
      })
    }
  }

  const displayEvents = [
    ...events.filter(({ id }) => !pairedTransfers.has(id)),
    ...internalTransfers,
    ...extra,
  ]
  const end = Date.parse(`${endDate ?? savedDay(data)}T23:59:59Z`)
  const start = windowSeconds ? end - windowSeconds * 1_000 : Number.NEGATIVE_INFINITY
  const grouped = new Map<string, ChartEvent[]>()
  for (const event of displayEvents) {
    const time = Date.parse(`${event.date}T12:00:00Z`)
    if (!Number.isFinite(time) || time < start || time > end) continue
    const existing = grouped.get(event.date)
    if (existing) existing.push(event)
    else grouped.set(event.date, [event])
  }

  return [...grouped]
    .map(([date, groupedEvents]) => ({
      id: `events:${date}`,
      date,
      events: groupedEvents.toSorted((left, right) => right.score - left.score),
      score: Math.max(...groupedEvents.map(({ score }) => score)),
    }))
    .toSorted((left, right) => right.score - left.score)
    .slice(0, eventLimit(windowSeconds))
    .toSorted((left, right) => left.date.localeCompare(right.date))
}

export function chartEventGroupLabel(group: ChartEventGroup) {
  const details = group.events.slice(0, 3).map((event) => {
    const value = event.amount == null ? '' : formatCurrency(event.amount)
    const profitLoss = event.profitLossPct == null ? '' : ` · ${formatPercent(event.profitLossPct)}`
    return `${formatActivityName(event.title)}${value ? ` ${value}` : ''}${profitLoss}${event.note ? ` · ${event.note}` : ''}`
  })
  const remainder = group.events.length - details.length
  return `${formatActivityDate(group.date)} · ${details.join(' · ')}${remainder ? ` · +${remainder} more` : ''}`
}
