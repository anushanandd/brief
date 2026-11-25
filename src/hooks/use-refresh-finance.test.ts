import { describe, expect, it, vi } from 'vitest'

import { emptySnapshot } from '../data/fixtures/records'
import { refreshFinanceSnapshot } from '../lib/api'
import { isFinanceSyncStale, isRefreshing, refreshOnce } from './use-refresh-finance'

vi.mock('../lib/api', () => ({
  isTauri: () => false,
  refreshFinanceSnapshot: vi.fn(),
  syncWallet: vi.fn(),
}))

describe('finance snapshot staleness', () => {
  it('marks the saved sync stale at the one-hour boundary', () => {
    const now = Date.parse('2026-09-10T12:00:00Z')

    expect(isFinanceSyncStale('2026-09-10T11:00:00Z', now)).toBe(true)
    expect(isFinanceSyncStale('2026-09-10T11:00:00.001Z', now)).toBe(false)
    expect(isFinanceSyncStale('invalid', now)).toBe(true)
  })
})

type Result = Awaited<ReturnType<typeof refreshFinanceSnapshot>>

/** Refreshes that finish when the test says, in the order they started. */
function pendingRefreshes() {
  const finish: Array<(result: Result) => void> = []
  vi.mocked(refreshFinanceSnapshot).mockReset()
  vi.mocked(refreshFinanceSnapshot).mockImplementation(
    () => new Promise<Result>((resolve) => finish.push(resolve)),
  )
  return finish
}
/** Answers the `index`th refresh Rust was asked for. */
function settle(finish: Array<(result: Result) => void>, index: number, value: Result) {
  const resolve = finish[index]
  if (!resolve) throw new Error(`Refresh ${index} was never asked for`)
  resolve(value)
}
// Only which refresh answered matters here; the refresh hands Rust's result through untouched.
const result = (name: string): Result => ({
  snapshot: { ...emptySnapshot(), syncWarnings: [name] },
  warnings: [],
})

describe('one refresh at a time', () => {
  it('joins a refresh already running, and starts a new one after it ends', async () => {
    const finish = pendingRefreshes()
    const first = refreshOnce()
    const second = refreshOnce()
    expect(isRefreshing()).toBe(true)
    settle(finish, 0, result('first'))
    await expect(Promise.all([first, second])).resolves.toEqual([result('first'), result('first')])
    expect(isRefreshing()).toBe(false)

    const third = refreshOnce()
    settle(finish, 1, result('second'))
    await expect(third).resolves.toEqual(result('second'))
    expect(vi.mocked(refreshFinanceSnapshot)).toHaveBeenCalledTimes(2)
  })

  it('reports a failed refresh once, without running it again', async () => {
    vi.mocked(refreshFinanceSnapshot).mockReset()
    vi.mocked(refreshFinanceSnapshot).mockRejectedValue(new Error('provider unavailable'))

    await expect(refreshOnce()).rejects.toThrow('provider unavailable')
    expect(vi.mocked(refreshFinanceSnapshot)).toHaveBeenCalledTimes(1)
    expect(isRefreshing()).toBe(false)
  })
})
