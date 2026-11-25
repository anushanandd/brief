import { describe, expect, it } from 'vitest'

import { classification } from '../data/fixtures/classification'
import { performance, seedSnapshot, trade, transaction } from '../data/fixtures/records'
import { buildChartEventGroups, chartEventGroupLabel } from './chart-events'

const leg = (id: string, amount: number, accountId: string, transferPairId?: string) =>
  transaction({
    id,
    merchant: id,
    category: 'Transfer',
    date: '2026-09-09',
    amount,
    account: accountId,
    accountId,
    classification: classification('transfer'),
    transferPairId,
    pending: false,
  })

const purchase = (id: string, amount: number) =>
  transaction({
    id,
    merchant: id,
    category: 'Shopping',
    date: '2026-09-09',
    postedOn: '2026-09-09',
    amount,
    account: 'Card',
    accountId: 'plaid:card',
    classification: classification('expense'),
    pending: false,
  })

describe('buildChartEventGroups', () => {
  it('keeps external money transfers directional on the all-accounts chart', () => {
    const data = seedSnapshot()
    data.updatedAt = '2026-09-10T20:00:00Z'
    data.netWorth = 100_000
    data.transactions = [
      transaction({
        id: 'external-in',
        merchant: 'External deposit',
        category: 'Transfer',
        date: '2026-09-08',
        amount: 1_500,
        account: 'Checking',
        accountId: 'plaid:checking',
        classification: classification('transfer'),
        pending: false,
      }),
      transaction({
        id: 'external-out',
        merchant: 'External withdrawal',
        category: 'Transfer',
        date: '2026-09-09',
        amount: -1_600,
        account: 'Checking',
        accountId: 'plaid:checking',
        classification: classification('transfer'),
        pending: false,
      }),
    ]
    data.trades = []

    const chartEvents = buildChartEventGroups(data, 'net-worth', 0).flatMap((group) => group.events)
    expect(chartEvents.map(({ title, direction }) => [title, direction])).toEqual([
      ['External deposit', 'in'],
      ['External withdrawal', 'out'],
    ])
    // A chart scrolled back to a day shows only what had happened by its end.
    const scrolled = buildChartEventGroups(data, 'net-worth', 7 * 86_400, [], '2026-09-08')
    expect(scrolled.flatMap((group) => group.events).map(({ title }) => title)).toEqual([
      'External deposit',
    ])
  })

  it('includes small directional trades and deduplicates internal transfers', () => {
    const data = seedSnapshot()
    data.updatedAt = '2026-09-10T20:00:00Z'
    data.netWorth = 100_000
    data.transactions = [
      transaction({
        id: 'salary',
        merchant: 'Payroll',
        category: 'Income',
        date: '2026-09-08',
        postedOn: '2026-09-08',
        amount: 4_000,
        account: 'Checking',
        accountId: 'plaid:checking',
        classification: classification('income'),
        pending: false,
      }),
      transaction({
        id: 'transfer-out',
        merchant: 'Transfer out',
        category: 'Transfer',
        date: '2026-09-09',
        amount: -2_000,
        account: 'Brokerage',
        accountId: 'snaptrade:brokerage',
        classification: classification('transfer'),
        transferPairId: 'transfer-in',
        pending: false,
      }),
      transaction({
        id: 'transfer-in',
        merchant: 'Transfer in',
        category: 'Transfer',
        date: '2026-09-09',
        amount: 2_000,
        account: 'Checking',
        accountId: 'plaid:checking',
        classification: classification('transfer'),
        transferPairId: 'transfer-out',
        pending: false,
      }),
    ]
    data.trades = [
      trade({
        id: 'buy',
        type: 'BUY',
        date: '2026-09-06',
        amount: -1_200,
        account: 'Brokerage',
        accountId: 'snaptrade:brokerage',
        ticker: 'VXUS',
      }),
      trade({
        id: 'sale',
        type: 'SELL',
        date: '2026-09-07',
        amount: 207.05,
        account: 'Brokerage',
        accountId: 'snaptrade:brokerage',
        ticker: 'VTI',
        estimatedRealizedGainPct: -12.5,
      }),
    ]
    data.brokeragePerformance = [
      performance({
        accountId: 'snaptrade:brokerage',
        name: 'Brokerage',
        institution: 'Broker',
        currentValue: 6_500,
        historySource: 'provider-estimated',
        performanceMethod: 'value-with-comparisons',
        points: [
          {
            date: '2026-09-07',
            value: 8_000,
            netDeposits: 8_000,
            sp500: 8_000,
            marketChange: null,
            marketChangePct: null,
          },
          {
            date: '2026-09-09',
            value: 6_500,
            netDeposits: 6_000,
            sp500: 6_000,
            marketChange: 500,
            marketChangePct: 6.25,
          },
        ],
      }),
    ]

    const allAccounts = buildChartEventGroups(data, 'net-worth', 0)
    expect(allAccounts.flatMap(({ events }) => events).map(({ title }) => title)).toEqual([
      'Bought VXUS',
      'Sold VTI',
      'Payroll',
      'Internal transfer',
    ])

    const brokerage = buildChartEventGroups(data, 'snaptrade:brokerage', 0)
    const brokerageEvents = brokerage.flatMap(({ events }) => events)
    expect(brokerageEvents.map(({ kind, direction }) => [kind, direction])).toEqual([
      ['buy', 'in'],
      ['sale', 'out'],
      ['transfer', 'out'],
    ])
    const [bought, sold, near] = brokerage
    if (!bought || !sold || !near) throw new Error('Expected three brokerage groups')
    expect(chartEventGroupLabel(sold)).toContain('Sold VTI $207.05 · −12.50%')
    expect(chartEventGroupLabel(near)).toContain('Near sold vti')
    expect(chartEventGroupLabel(bought)).toContain('Bought VXUS')
  })

  it('joins only the transfer legs Rust paired, as Activity shows them', () => {
    const data = seedSnapshot()
    data.updatedAt = '2026-09-10T20:00:00Z'
    data.netWorth = 100_000
    data.transactions = [
      leg('paired out', -2_000, 'plaid:savings', 'paired in'),
      leg('paired in', 2_000, 'plaid:checking', 'paired out'),
      // The same amount between two accounts on the same day, which Rust left unpaired.
      leg('unpaired out', -2_000, 'plaid:savings'),
      leg('unpaired in', 2_000, 'plaid:checking'),
    ]
    data.trades = []
    const titles = buildChartEventGroups(data, 'net-worth', 0)
      .flatMap(({ events }) => events)
      .map(({ title }) => title)
    expect(titles.toSorted()).toEqual(['Internal transfer', 'unpaired in', 'unpaired out'])
  })

  it("marks a purchase by Rust's spending for the saved month", () => {
    const data = seedSnapshot()
    data.updatedAt = '2026-09-10T20:00:00Z'
    data.calendarDate = '2026-09-10'
    data.transactions = [purchase('Smaller', -800), purchase('Larger', -1_200)]
    data.trades = []
    if (!data.insights) throw new Error('Expected insights')
    data.insights.activityMonths = [{ period: '2026-09', spent: 10_000, income: 0, net: -10_000 }]
    const titles = buildChartEventGroups(data, 'net-worth', 0)
      .flatMap(({ events }) => events)
      .map(({ title }) => title)
    expect(titles).toEqual(['Larger'])
  })
})
