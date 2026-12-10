// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToString } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

import { emptyRollup, insights } from '../data/fixtures/insights'
import { emptySnapshot } from '../data/fixtures/records'
import { getSavedMarket } from '../lib/api'
import { subscribeLiveMarket } from '../lib/live-market'
import type { FinanceSnapshot, MarketSnapshots } from '../lib/schema'
import { queryClient } from '../query-client'
import { LiveMarketProvider } from './live-market-provider'
import { snapshotKey } from './use-finance'
import { useLiveFinance } from './use-live-finance'

const saved = vi.hoisted(() => ({ data: undefined as FinanceSnapshot | undefined }))

vi.mock('../lib/api', () => ({ isTauri: () => true, getSavedMarket: vi.fn() }))
vi.mock('../lib/live-market', async (actual) => ({
  ...(await actual<typeof import('../lib/live-market')>()),
  subscribeLiveMarket: vi.fn(() => () => undefined),
}))
vi.mock('./use-finance', async (actual) => ({
  ...(await actual<typeof import('./use-finance')>()),
  useFinance: () => ({
    data: saved.data ?? { ...emptySnapshot(), revision: 4 },
    marketSymbols: ['TEST'],
    liveMarketEnabled: true,
    isLoading: false,
    integrationStatusLoading: false,
  }),
}))

function Values() {
  const finance = useLiveFinance()
  return (
    <p>
      {JSON.stringify({
        value: finance.data?.netWorth,
        saved: finance.marketIsSaved,
        state: finance.marketPriceState,
        pending: finance.startupPending,
        note: finance.marketPriceNote,
        analysisReady: finance.analysisReady,
      })}
    </p>
  )
}

function renderSaved(revision: number) {
  const base = { ...emptySnapshot(), revision: 4 }
  const market: MarketSnapshots = {
    cached: true,
    snapshots: {},
    session: 'Market closed',
    feed: 'iex',
    delayMinutes: 0,
    asOf: '2026-09-18T20:00:00Z',
    nextTransitionAt: null,
    pollIntervalMs: 300000,
    historyFeed: 'iex',
    historyDelayMinutes: 0,
    projection: {
      ...base,
      revision,
      netWorth: 123,
      brokeragePerformance: [],
      rollup: emptyRollup(),
    },
  }
  const client = new QueryClient()
  client.setQueryData(['startup-market', ...snapshotKey(base)], market)
  const html = renderToString(
    <QueryClientProvider client={client}>
      <LiveMarketProvider>
        <Values />
      </LiveMarketProvider>
    </QueryClientProvider>,
  )
  client.clear()
  return html.replaceAll('&quot;', '"')
}

it('uses a compatible saved valuation without presenting it as live or waiting for the network', () => {
  const html = renderSaved(4)
  expect(html).toContain('"value":123')
  expect(html).toContain('"saved":true')
  expect(html).toContain('"state":"loading"')
  expect(html).toContain('"pending":false')
  expect(html).toContain('Saved market observations')
  expect(html).toContain('"analysisReady":false')
})

it('discards a saved valuation from a different committed revision', () => {
  const html = renderSaved(3)
  expect(html).toContain('"value":0')
  expect(html).toContain('"saved":false')
})

const view = (netWorth: number, computedAt: string): FinanceSnapshot => ({
  ...emptySnapshot(),
  revision: 4,
  netWorth,
  insights: insights({ computedAt }),
})

const frame = (netWorth: number, cached: boolean): MarketSnapshots => ({
  cached,
  snapshots: {},
  session: 'Market closed',
  feed: 'iex',
  delayMinutes: 0,
  asOf: '2026-09-18T20:00:00Z',
  nextTransitionAt: null,
  pollIntervalMs: 10000,
  historyFeed: 'iex',
  historyDelayMinutes: 0,
  projection: {
    ...emptySnapshot(),
    revision: 4,
    netWorth,
    brokeragePerformance: [],
    rollup: emptyRollup(),
  },
})

it('an edit Rust recomputed drops the held frame and shows the edited totals', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // The saved frame answers at startup; the re-read after the edit hasn't answered yet.
  vi.mocked(getSavedMarket)
    .mockResolvedValueOnce(frame(300, true))
    .mockReturnValue(new Promise(() => undefined))
  saved.data = view(100, '2026-09-18T12:00:00Z')
  const client = new QueryClient({ defaultOptions: queryClient.getDefaultOptions() })
  const host = document.createElement('div')
  const root = createRoot(host)
  const render = () =>
    act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <LiveMarketProvider>
            <Values />
          </LiveMarketProvider>
        </QueryClientProvider>,
      ),
    )
  const shown = () => host.textContent

  await render()
  const onUpdate = vi.mocked(subscribeLiveMarket).mock.calls[0]?.[2]
  await act(async () => onUpdate?.(frame(500, false), true))
  expect(shown()).toContain('"value":500')
  expect(shown()).toContain('"state":"active"')

  saved.data = view(200, '2026-09-18T12:05:00Z')
  await render()
  expect(shown()).toContain('"value":200')
  expect(shown()).toContain('"state":"active"')
  expect(getSavedMarket).toHaveBeenCalledTimes(2)
  expect(subscribeLiveMarket).toHaveBeenCalledTimes(1)

  await act(async () => root.unmount())
  client.clear()
  saved.data = undefined
  vi.unstubAllGlobals()
})
