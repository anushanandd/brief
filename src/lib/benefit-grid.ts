import { formatCurrency, formatCurrencyRange, formatShortDay } from './format'
import type { BenefitHistory, BenefitPeriod, CardBenefits } from './schema'

const yearOf = (period: BenefitPeriod) => Number(period.start.slice(0, 4))

/** Years with periods, newest first; this year always. */
export function benefitYears(card: CardBenefits | undefined, today: string) {
  const years = new Set([
    Number(today.slice(0, 4)),
    ...(card?.history ?? []).flatMap(({ periods }) => periods.map(yearOf)),
  ])
  return [...years].toSorted((left, right) => right - left)
}

/** A benefit's periods in one year. */
export const periodsIn = (benefit: BenefitHistory, year: number) =>
  benefit.periods.filter((period) => yearOf(period) === year)

export type BenefitGridCell =
  | { kind: 'period'; period: BenefitPeriod; span: number }
  | { kind: 'gap'; span: number }

/**
 * A row's twelve month columns: each period spans the columns Rust gave it, and gaps fill the
 * rest. A period that starts in a month the one before ended in takes the next column.
 */
export function gridCells(periods: BenefitPeriod[]): BenefitGridCell[] {
  const cells: BenefitGridCell[] = []
  let month = 0
  for (const period of periods.toSorted((left, right) => left.start.localeCompare(right.start))) {
    const first = Math.max(period.firstMonth, month)
    if (period.lastMonth < first) continue
    if (first > month) cells.push({ kind: 'gap', span: first - month })
    cells.push({ kind: 'period', period, span: period.lastMonth - first + 1 })
    month = period.lastMonth + 1
  }
  if (month < 12) cells.push({ kind: 'gap', span: 12 - month })
  return cells
}

/**
 * The rows a year shows: benefits that aren't hidden, and a retired one only while it has
 * credits that year.
 */
export function benefitRows(
  card: CardBenefits | undefined,
  year: number,
  hiddenBenefitIds: readonly string[],
) {
  return (card?.history ?? []).filter(
    (benefit) =>
      !hiddenBenefitIds.includes(benefit.id) &&
      periodsIn(benefit, year).length > 0 &&
      (!benefit.retired || periodsIn(benefit, year).some(({ credited }) => credited !== 0)),
  )
}

/**
 * One benefit's year as Rust summed it, or none for a year it didn't; a benefit estimated from
 * charges adds nothing.
 */
export const benefitYearTotals = (benefit: BenefitHistory | undefined, year: number) =>
  benefit?.years.find((entry) => entry.year === year)

/**
 * The card's year over the benefits shown, as Rust summed it, with the part of what it captured
 * that landed on purchases made for someone else: the allowance was used, but the saving went
 * to them. None for a year Rust didn't sum, or a card without rules.
 */
export const cardYearTotals = (card: Pick<CardBenefits, 'years'> | undefined, year: number) =>
  card?.years.find((entry) => entry.year === year)

export const periodStateText: Record<BenefitPeriod['state'], string> = {
  full: 'Used in full',
  partial: 'Partly used',
  missed: 'Missed',
  open: 'Open',
  settling: 'Settling',
  future: 'Not started',
  'not-visible': 'Not on card',
  'likely-used': 'Likely used',
  'before-history': 'Before history',
  'not-tracked': 'No credit',
}

const planned = (period: BenefitPeriod) => {
  const amount = period.plannedTotal
  return amount > 0 ? ` · ${formatCurrency(amount)} estimated` : ''
}

/** One line for a period: what was credited, what it left, and what should still come. */
export function periodSummary(period: BenefitPeriod) {
  const range = formatCurrencyRange
  switch (period.state) {
    case 'full':
      return `${formatCurrency(period.credited)} credited`
    case 'partial':
      return `${formatCurrency(period.credited)} of ${formatCurrency(period.cap)} · ${range(period.unused)} missed`
    case 'missed':
      return `${range(period.unused)} missed`
    case 'open':
      return `${formatCurrency(period.credited)} credited · ${period.left ? `${range(period.left)} left · ` : ''}ends ${formatShortDay(period.end)}${planned(period)}`
    case 'settling':
      return `${formatCurrency(period.credited)} credited so far`
    case 'future':
      return `Opens ${formatShortDay(period.start)}${planned(period)}`
    case 'not-visible':
      return "Spent in the partner's app"
    case 'likely-used':
      return 'A partner charge suggests it ran out'
    case 'before-history':
      return period.credited ? `${formatCurrency(period.credited)} credited` : 'Before history'
    default:
      return 'No credit'
  }
}
