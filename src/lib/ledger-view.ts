import { z } from 'zod'

import type { FigureUnit } from './bindings/FigureUnit'
import { formatCurrency } from './format'

const unitSchema = z.enum([
  'money',
  'count',
  'percent',
  'number',
  'date',
  'year',
  'text',
]) satisfies z.ZodType<FigureUnit>

/** One read-only ledger query, the figures native code returned for it, and what each is. */
export const ledgerCallSchema = z.object({
  name: z.string(),
  arguments: z.record(z.string(), z.unknown()),
  result: z.record(z.string(), z.unknown()),
  units: z.record(z.string(), unitSchema),
})
export type LedgerCall = z.infer<typeof ledgerCallSchema>

export type LedgerCell = { text: string; sensitive: boolean }
export type LedgerView = {
  title: string
  scope: string
  facts: Array<{ label: string } & LedgerCell>
  table?: { columns: string[]; rows: LedgerCell[][]; more: number }
}

const titles: Record<string, string> = {
  listAccounts: 'Accounts',
  spendingByCategory: 'Spending by category',
  cashFlow: 'Cash flow',
  searchTransactions: 'Transactions',
  merchantHistory: 'Merchant history',
  upcomingActivity: 'Expected activity',
  monthPlan: 'This month',
  topHoldings: 'Largest holdings',
  creditCards: 'Credit cards',
  taxSummary: 'Taxes',
  trips: 'Trips',
  subscriptions: 'Subscriptions',
  dividendIncome: 'Dividend income',
  explanations: 'Explained by rules',
  chapters: 'Chapters',
}
/** Each list's columns in reading order, since a result's keys arrive sorted by name. */
const columnOrder: Record<string, string[]> = {
  listAccounts: ['name', 'type', 'balance', 'institution'],
  spendingByCategory: ['category', 'spending', 'transactions'],
  searchTransactions: ['date', 'merchant', 'amount', 'account'],
  merchantHistory: ['month', 'netAmount', 'transactions'],
  upcomingActivity: ['date', 'title', 'estimatedAmount', 'account'],
  monthPlan: ['category', 'spent', 'projected', 'typical'],
  topHoldings: ['ticker', 'name', 'value', 'totalChangePercent'],
  creditCards: ['card', 'balance', 'limit', 'utilizationPercent'],
  taxSummary: ['ticker', 'avoidBuyingThrough', 'loss'],
  trips: ['destination', 'start', 'total', 'perDay'],
  subscriptions: ['name', 'amount', 'frequency', 'nextDate'],
  dividendIncome: ['ticker', 'exDate', 'amount', 'payableDate'],
}
const MAX_ROWS = 6
const MAX_COLUMNS = 4

const label = (key: string) => {
  const words = key.replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase()
  return words.charAt(0).toUpperCase() + words.slice(1)
}

/** Formats one native figure by its unit. Amounts are marked so screen privacy can mask them. */
function cell(value: unknown, unit: FigureUnit | undefined): LedgerCell | undefined {
  if (value == null) return { text: '—', sensitive: false }
  if (typeof value === 'number') {
    if (unit === 'money') return { text: formatCurrency(value), sensitive: true }
    if (unit === 'percent') return { text: `${value.toFixed(2)}%`, sensitive: false }
    if (unit === 'year') return { text: String(value), sensitive: false }
    return { text: value.toLocaleString('en-US'), sensitive: false }
  }
  if (typeof value === 'string') return { text: value, sensitive: false }
  if (typeof value === 'boolean') return { text: value ? 'Yes' : 'No', sensitive: false }
  return undefined
}

const isRow = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/**
 * Lays out a ledger result for reading: its single figures, then its first list as a short
 * table. Nothing is computed; values are shown as native code returned them.
 */
export function ledgerView({ name, arguments: args, result, units }: LedgerCall): LedgerView {
  const text = (key: string) => (typeof result[key] === 'string' ? result[key] : undefined)
  const start = text('start') ?? text('from') ?? text('searchedFrom')
  const end = text('end') ?? text('throughDate')
  const subject = [args.merchant, args.text, args.category, args.name].find(
    (value): value is string => typeof value === 'string' && value.trim().length > 0,
  )
  // Dates are the scope's, not facts of their own.
  const facts = Object.entries(result).flatMap(([key, value]) => {
    if (units[key] === 'date' || typeof value === 'object') return []
    const formatted = cell(value, units[key])
    return formatted ? [{ label: label(key), ...formatted }] : []
  })
  const list = Object.values(result).find(
    (value): value is Record<string, unknown>[] =>
      Array.isArray(value) && value.length > 0 && value.every(isRow),
  )
  const first = list?.[0]
  const columns = first
    ? (columnOrder[name]?.filter((key) => key in first) ?? Object.keys(first))
        .filter((key) => cell(first[key], units[key]) !== undefined)
        .slice(0, MAX_COLUMNS)
    : []
  return {
    title: titles[name] ?? label(name),
    scope: [subject, start && end ? `${start} to ${end}` : (start ?? end)]
      .filter(Boolean)
      .join(' · '),
    facts,
    ...(list && columns.length
      ? {
          table: {
            columns: columns.map(label),
            rows: list
              .slice(0, MAX_ROWS)
              .map((row) =>
                columns.map((key) => cell(row[key], units[key]) ?? { text: '—', sensitive: false }),
              ),
            more: Math.max(0, list.length - MAX_ROWS),
          },
        }
      : {}),
  }
}
