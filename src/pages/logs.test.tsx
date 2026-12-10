import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { renderToString } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

import empty from '../data/empty.json'
import { detectorLabel, LogsPage } from './logs'

const market = vi.hoisted(() => ({ state: 'active', saved: false }))
const finance = vi.hoisted(() => ({ accounts: [] as object[] }))
vi.mock('../components/workspace-header', () => ({ WorkspaceHeader: () => <h1>Diagnostics</h1> }))
vi.mock('../hooks/use-refresh-finance', () => ({ useFinanceRefreshState: () => false }))
vi.mock('../hooks/use-finance', () => ({
  useFinance: () => ({
    data: { ...empty, revision: 1, accounts: [...empty.accounts, ...finance.accounts] },
    integrationStatus: {
      plaid: true,
      snaptrade: true,
      alpaca: true,
      alphaVantage: true,
      sec: false,
    },
    marketSymbols: ['TEST'],
  }),
}))
vi.mock('../hooks/use-live-finance', () => ({
  useLiveFinance: () => ({
    data: { ...empty, holdings: [{ ticker: 'TEST', marketAsOf: '2026-09-18T20:00:00Z' }] },
    marketPriceState: market.state,
    marketIsSaved: market.saved,
    marketPriceMessage: market.state === 'error' ? 'Synthetic market failure' : undefined,
  }),
}))

function renderLogs(syncRuns: unknown[] = []) {
  const client = new QueryClient()
  client.setQueryData(['sync-runs', 1], syncRuns)
  const html = renderToString(
    <QueryClientProvider client={client}>
      <LogsPage />
    </QueryClientProvider>,
  )
  client.clear()
  return html
}

it('reads current market status and observation times and counts every configured provider', () => {
  market.state = 'active'
  market.saved = false
  const html = renderLogs()
  expect(html).toContain('<strong>Live</strong>')
  expect(html).toContain('dateTime="2026-09-18T20:00:00Z"')
  expect(html.replaceAll('<!-- -->', '')).toContain('4 of 5 configured')
})

it('keeps a failed market refresh visible when saved observations remain available', () => {
  market.state = 'error'
  market.saved = true
  const html = renderLogs()
  expect(html).toContain('Saved · unavailable')
  expect(html).toContain('Synthetic market failure')
})

it('shows a compact provider failure without exposing raw provider payloads', () => {
  const html = renderLogs([
    {
      id: 'run',
      startedAt: '2026-09-18T20:00:00Z',
      finishedAt: '2026-09-18T20:00:01Z',
      outcome: 'failed',
      warnings: [],
      errorCode: 'provider_refresh_failed',
      details: {
        phase: 'provider',
        warningCount: 0,
        providers: [
          {
            provider: 'Plaid',
            endpoint: '/accounts/get',
            kind: 'provider',
            httpStatus: 429,
            errorCode: 'INSTITUTION_RATE_LIMIT',
            attempts: 1,
            retryable: true,
            retryAt: '2026-09-18T21:00:00Z',
          },
        ],
        stages: {},
      },
    },
  ])

  expect(html).toContain('Plaid · INSTITUTION_RATE_LIMIT')
  expect(html).toContain('retry after')
  expect(html).not.toContain('/accounts/get')
})

it('shows what each provider used and how long each stage took', () => {
  const html = renderLogs([
    {
      id: 'run',
      startedAt: '2026-09-18T20:00:00Z',
      finishedAt: '2026-09-18T20:00:08Z',
      outcome: 'committed',
      warnings: [],
      details: {
        phase: 'committed',
        warningCount: 0,
        providers: [],
        runs: [
          { provider: 'Plaid', requests: 7, retries: 1, bytes: 312_000, durationMs: 4_200 },
          { provider: 'Alpaca', requests: 2, retries: 0, bytes: 800 },
        ],
        stages: { fetchMs: 6_400, projectMs: 800, commitMs: 150 },
        snapshotBytes: 2_400_000,
        changes: { added: 12, settled: 1, removed: 0, amended: 0, backfilled: 40 },
      },
    },
  ])

  expect(html).toContain('12 new, 1 settled, 40 older')
  expect(html).toContain('Plaid 4.2 s 7 requests 1 retry 312 KB')
  expect(html).toContain('Alpaca 2 requests 1 KB')
  expect(html).toContain('fetch 6.4 s · project 0.8 s · save 0.1 s · snapshot 2.4 MB')
})

it('shows a balance dated to a day on that day, in any time zone', () => {
  finance.accounts = [
    {
      id: 'house',
      name: 'House',
      institution: 'Manual',
      type: 'property',
      value: 100_000,
      balanceAsOf: '2026-09-01',
    },
  ]
  const html = renderLogs()
  finance.accounts = []
  expect(html).toContain('Sep 1, 2026')
  expect(html).not.toContain('Aug 31')
})

it('makes every Diagnostics list a keyboard region whose rows J and K step through', () => {
  market.state = 'active'
  market.saved = false
  const html = renderLogs([
    {
      id: 'run',
      startedAt: '2026-09-18T20:00:00Z',
      finishedAt: '2026-09-18T20:00:01Z',
      outcome: 'committed',
      warnings: [],
      details: { phase: 'committed', warningCount: 0, providers: [], stages: {} },
    },
  ])
  const regions = [...html.matchAll(/<[a-z]+[^>]*\sdata-keyboard-region="true"[^>]*>/g)].map(
    ([tag]) => /aria-label="([^"]+)"/.exec(tag)?.[1],
  )
  expect(regions).toEqual(
    expect.arrayContaining([
      'Connections',
      'Quote timestamps',
      'Sync history',
      'Summary runs',
      'Calibration',
      'Change log',
      'Runtime activity',
      'Source timestamps',
    ]),
  )
  // Each provider, the quoted symbol, and the refresh are rows.
  expect(html).toMatch(/class="list-row market-data-row" data-keyboard-row="true" tabindex="-1"/i)
  expect(html).toMatch(/class="list-row activity-log-row" data-keyboard-row="true" tabindex="-1"/i)
  expect(html.match(/class="list-row connection-row" data-keyboard-row="true"/g)).toHaveLength(5)
})

it('names each detector whose precision Diagnostics shows, and says when there is none', () => {
  expect(detectorLabel('category-suggestion')).toBe('Suggested categories')
  expect(renderLogs()).toContain('No answers to Brief’s suggestions yet.')
})
