import type { LivelinePoint } from 'liveline'

import { dayKey } from './dates'
import { chartPeriod } from './graph-preferences'
import type { ChartChanges } from './schema'

const MAX_LIVE_POINTS = 7 * 24 * 60
const DATE_PATTERN = /^\d{4}-\d{2}-\d{2}$/

export const minute = (time: number) => Math.floor(time / 60) * 60

export function appendLiveChartPoint(
  points: LivelinePoint[],
  value: number,
  time: number,
): LivelinePoint[] {
  if (!Number.isFinite(value) || !Number.isFinite(time)) return points
  const last = points.at(-1)
  const next = { time: minute(time), value }
  if (last && (next.time < last.time || (next.time === last.time && next.value === last.value)))
    return points
  const updated =
    last && minute(last.time) === next.time ? [...points.slice(0, -1), next] : [...points, next]
  return updated.slice(-MAX_LIVE_POINTS)
}

export function upsertLiveChartPoint(
  points: LivelinePoint[],
  value: number,
  time: number,
): LivelinePoint[] {
  if (!Number.isFinite(value) || !Number.isFinite(time)) return points
  const next = { time: minute(time), value }
  const existing = points.findIndex((point) => minute(point.time) === next.time)
  if (existing >= 0) {
    if (points[existing]?.value === next.value) return points
    return [...points.slice(0, existing), next, ...points.slice(existing + 1)]
  }
  return [...points, next].toSorted((left, right) => left.time - right.time).slice(-MAX_LIVE_POINTS)
}

/**
 * A line split at its last observed day: what was observed, and the estimate after it, which
 * starts at that last observation so the two lines meet. Without `estimatedAfter`, all of it
 * is observed.
 */
export function splitAtEstimate(points: LivelinePoint[], estimatedAfter: string | undefined) {
  const last = estimatedAfter
    ? points.findLastIndex(
        (point) => point.time <= Date.parse(`${estimatedAfter}T23:59:59Z`) / 1_000,
      )
    : -1
  if (last < 0 || last === points.length - 1) return { observed: points, estimated: [] }
  return { observed: points.slice(0, last + 1), estimated: points.slice(last) }
}

export function chartPointAtOrAfter(points: LivelinePoint[], time: number) {
  return points.find((point) => point.time >= time) ?? points.at(-1)
}

/** The line's last point at or before `time`, the value a chart ending then shows. */
export function chartPointAtOrBefore(points: LivelinePoint[], time: number) {
  return points.findLast((point) => point.time <= time) ?? points[0]
}

/** The noon UTC a saved day is drawn at, where a chart scrolled back to that day ends. */
export const chartDayTime = (date: string) => Date.parse(`${date}T12:00:00Z`) / 1_000

/** The first day a chart draws, from its start date on. */
export function firstChartDay(points: LivelinePoint[], startDate?: string) {
  const first = chartPointsFromStartDate(points, startDate)[0]
  return first ? dayKey(first.time * 1_000) : undefined
}

/**
 * A value chart's change over a window, as Rust read it from the same line: saved, or at the
 * live points when the market stream is on. Undefined when Rust has no reading, which isn't a
 * change of zero.
 */
export function chartRangeChange(changes: ChartChanges, series: string, windowSeconds: number) {
  return changes.find((chart) => chart.series === series)?.windows[chartPeriod(windowSeconds)]
}

// Halves away from zero, as Rust rounds.
const round2 = (value: number) => (Math.sign(value) * Math.round(Math.abs(value) * 100)) / 100

/**
 * A chart's change over the window ending `now`, measured from the points drawn by then as
 * Rust's `chart_change::range_change` measures each day's, so a chart moving between the days
 * Rust measured reads the same figure it settles on. Only a moving chart's readout uses it.
 */
export function chartChangeAt(points: LivelinePoint[], windowSeconds: number, now: number) {
  // shortcut: the interface repeats Rust's range_change for frames between measured days; move
  // it behind a Rust call if a scroll ever needs a figure Rust didn't already settle on.
  const drawn = points.filter((point) => point.time <= now)
  const first = drawn[0]
  const last = drawn.at(-1)
  if (!first || !last) return undefined
  const boundary = windowSeconds > 0 ? now - windowSeconds : first.time
  const index = drawn.findIndex((point) => point.time >= boundary)
  const after = drawn[index] ?? last
  const before = index > 0 ? drawn[index - 1]! : after
  const elapsed = after.time - before.time
  const baseline =
    boundary <= first.time
      ? first.value
      : boundary >= last.time
        ? last.value
        : before.value +
          (after.value - before.value) * (elapsed > 0 ? (boundary - before.time) / elapsed : 0)
  const change = last.value - baseline
  return {
    change: round2(change),
    percent: baseline ? round2((change / Math.abs(baseline)) * 100) : null,
  }
}

export function chartPointsFromStartDate(points: LivelinePoint[], startDate?: string) {
  if (!startDate || !DATE_PATTERN.test(startDate)) return points
  const startTime = Date.parse(`${startDate}T00:00:00Z`) / 1_000
  return Number.isFinite(startTime) ? points.filter(({ time }) => time >= startTime) : points
}

/**
 * A value chart's net deposits and S&P 500 lines from its daily points, as Rust recorded them;
 * a value-only chart, or none, has neither.
 */
export function referenceLines(
  view:
    | {
        performanceMethod?: string | null
        points: Array<{ date: string; netDeposits?: number | null; sp500?: number | null }>
      }
    | undefined,
  now: number,
): { netDeposits?: LivelinePoint[]; benchmark?: LivelinePoint[] } {
  if (!view?.points.length || view.performanceMethod === 'value-only') return {}
  const { points } = view
  const line = (pick: (point: (typeof points)[number]) => number | null | undefined) =>
    points.flatMap((point) => {
      const value = pick(point)
      return typeof value === 'number' ? [{ date: point.date, value }] : []
    })
  const deposits = line(({ netDeposits }) => netDeposits)
  const benchmark = line(({ sp500 }) => sp500)
  return {
    netDeposits: buildLiveChartData(deposits, [], deposits.at(-1)?.value ?? 0, now),
    benchmark: benchmark.length
      ? buildLiveChartData(benchmark, [], benchmark.at(-1)!.value, now)
      : undefined,
  }
}

export function buildLiveChartData(
  history: Array<{ date: string; value: number }>,
  live: LivelinePoint[],
  currentValue: number,
  now: number,
): LivelinePoint[] {
  const liveWithCurrent = live.length ? live : appendLiveChartPoint([], currentValue, now)
  const liveDates = new Set(liveWithCurrent.map((point) => dayKey(point.time * 1_000)))
  const historical = history.flatMap((point): LivelinePoint[] => {
    if (!DATE_PATTERN.test(point.date) || !Number.isFinite(point.value)) return []
    const time = Date.parse(`${point.date}T12:00:00Z`) / 1_000
    return Number.isFinite(time) && !liveDates.has(point.date) ? [{ time, value: point.value }] : []
  })
  const merged = [...historical, ...liveWithCurrent]
    .filter((point) => Number.isFinite(point.time) && Number.isFinite(point.value))
    .toSorted((left, right) => left.time - right.time)

  return [...new Map(merged.map((point) => [point.time, point])).values()]
}
